/* SPDX-License-Identifier: Apache-2.0
 * Copyright 2026 Plutos OS contributors.
 *
 * pap-qt-ring-check PEER: checks the C ring producer (src/ring.c) against
 * the Rust RingConsumer, which is the reference. PEER is pap-schema's
 * `ring_peer` example: it opens the ring as the helper does (fd 3 memfd,
 * fd 4 eventfd) and reports every frame it drains with its length and hash.
 * Prints "ok: NAME" per check and exits 0 when all pass; on the first
 * mismatch it prints "FAIL: why" and exits 1.
 */
#define _GNU_SOURCE
#include "../src/ring.h"

#include <errno.h>
#include <fcntl.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <unistd.h>

static const char *peer_path;

#define FAIL(...)                                                                                  \
    do {                                                                                           \
        printf("FAIL: ");                                                                          \
        printf(__VA_ARGS__);                                                                       \
        printf("\n");                                                                              \
        fflush(stdout);                                                                            \
        exit(1);                                                                                   \
    } while (0)

static uint64_t fnv(const unsigned char *b, size_t n)
{
    uint64_t h = 0xcbf29ce484222325ull;
    for (size_t i = 0; i < n; i++) {
        h ^= b[i];
        h *= 0x100000001b3ull;
    }
    return h;
}

static uint64_t rng_state = 0x9e3779b97f4a7c15ull;
static uint64_t next_random(void)
{
    rng_state ^= rng_state << 13;
    rng_state ^= rng_state >> 7;
    rng_state ^= rng_state << 17;
    return rng_state;
}

/* A frame of `len` bytes of pseudo-random content. */
static unsigned char *make_frame(size_t len)
{
    unsigned char *f = malloc(len);
    if (!f)
        FAIL("out of memory");
    for (size_t i = 0; i < len; i++)
        f[i] = (unsigned char)next_random();
    return f;
}

typedef struct peer {
    pid_t pid;
    FILE *in;  /* to the peer's stdin */
    FILE *out; /* from the peer's stdout */
} peer;

/* Moves `fd` to `target` in a child about to exec, without CLOEXEC. */
static void place_fd(int fd, int target)
{
    if (fd == target) {
        int fl = fcntl(fd, F_GETFD);
        fcntl(fd, F_SETFD, fl & ~FD_CLOEXEC);
    } else if (dup2(fd, target) < 0) {
        _exit(127);
    }
}

static peer start_peer(const pap_ring *r, size_t said_size)
{
    int to[2], from[2];
    if (pipe2(to, O_CLOEXEC) != 0 || pipe2(from, O_CLOEXEC) != 0)
        FAIL("pipe: %s", strerror(errno));
    pid_t pid = fork();
    if (pid < 0)
        FAIL("fork: %s", strerror(errno));
    if (pid == 0) {
        /* First out of the way of 0, 1, 3 and 4, then into place. */
        int in = fcntl(to[0], F_DUPFD_CLOEXEC, 100);
        int out = fcntl(from[1], F_DUPFD_CLOEXEC, 100);
        int memfd = fcntl(r->memfd, F_DUPFD_CLOEXEC, 100);
        int wake = fcntl(r->wake, F_DUPFD_CLOEXEC, 100);
        if (in < 0 || out < 0 || memfd < 0 || wake < 0)
            _exit(127);
        place_fd(in, 0);
        place_fd(out, 1);
        place_fd(memfd, 3);
        place_fd(wake, 4);
        char size[32];
        snprintf(size, sizeof size, "%zu", said_size);
        execl(peer_path, peer_path, size, (char *)NULL);
        _exit(127);
    }
    close(to[0]);
    close(from[1]);
    peer p = {pid, fdopen(to[1], "w"), fdopen(from[0], "r")};
    if (!p.in || !p.out)
        FAIL("fdopen: %s", strerror(errno));
    return p;
}

static void read_line(peer *p, char *buf, size_t n)
{
    if (!fgets(buf, (int)n, p->out))
        FAIL("the peer said nothing more (it exited?)");
    buf[strcspn(buf, "\n")] = 0;
}

static void stop_peer(peer *p)
{
    fprintf(p->in, "quit\n");
    fclose(p->in);
    fclose(p->out);
    int status;
    waitpid(p->pid, &status, 0);
}

/* What one drain gave. */
typedef struct drained {
    size_t n;
    size_t len[4096];
    uint64_t hash[4096];
    int resync;
} drained;

static drained drain(peer *p)
{
    static drained d;
    char line[256];
    memset(&d, 0, sizeof d);
    fprintf(p->in, "drain\n");
    fflush(p->in);
    read_line(p, line, sizeof line);
    if (sscanf(line, "frames %zu", &d.n) != 1 || d.n > 4096)
        FAIL("the peer answered \"%s\" to drain", line);
    for (size_t i = 0; i < d.n; i++) {
        read_line(p, line, sizeof line);
        unsigned long long h;
        if (sscanf(line, "frame %zu %llx", &d.len[i], &h) != 2)
            FAIL("the peer said \"%s\", not a frame", line);
        d.hash[i] = h;
    }
    read_line(p, line, sizeof line);
    if (sscanf(line, "resync %d", &d.resync) != 1)
        FAIL("the peer said \"%s\", not resync", line);
    read_line(p, line, sizeof line);
    if (strcmp(line, "end") != 0)
        FAIL("the peer said \"%s\", not end", line);
    return d;
}

/* Frames written and not yet drained, to compare with what the peer reads. */
typedef struct sent {
    size_t n;
    size_t len[4096];
    uint64_t hash[4096];
} sent;

static void note(sent *s, const unsigned char *f, size_t len)
{
    if (s->n >= 4096)
        FAIL("too many frames between drains");
    s->len[s->n] = len;
    s->hash[s->n] = fnv(f, len);
    s->n++;
}

static void expect(peer *p, sent *s, int resync, const char *what)
{
    drained d = drain(p);
    if (d.n != s->n)
        FAIL("%s: the consumer read %zu frames, %zu were written", what, d.n, s->n);
    for (size_t i = 0; i < d.n; i++) {
        if (d.len[i] != s->len[i] || d.hash[i] != s->hash[i])
            FAIL("%s: frame %zu came out as %zu bytes (%016llx), not %zu (%016llx)", what, i,
                 d.len[i], (unsigned long long)d.hash[i], s->len[i],
                 (unsigned long long)s->hash[i]);
    }
    if (d.resync != resync)
        FAIL("%s: the consumer saw resync %d, not %d", what, d.resync, resync);
    s->n = 0;
}

static void sizes_are_checked(void)
{
    const size_t bad[] = {0, 64 * 1024, PAP_RING_MIN_BYTES - 8, PAP_RING_MIN_BYTES + 4096,
                          3 * 64 * 1024, PAP_RING_MAX_BYTES * 2};
    for (size_t i = 0; i < sizeof bad / sizeof bad[0]; i++) {
        pap_ring r;
        int rc = pap_ring_create(&r, bad[i]);
        if (rc != -EINVAL)
            FAIL("a ring of %zu bytes was made (rc %d)", bad[i], rc);
    }
    const size_t good[] = {PAP_RING_MIN_BYTES, PAP_RING_DEFAULT_BYTES, PAP_RING_MAX_BYTES};
    for (size_t i = 0; i < sizeof good / sizeof good[0]; i++) {
        pap_ring r;
        int rc = pap_ring_create(&r, good[i]);
        if (rc != 0)
            FAIL("a ring of %zu bytes was refused (rc %d)", good[i], rc);
        int seals = fcntl(r.memfd, F_GET_SEALS);
        int want = F_SEAL_GROW | F_SEAL_SHRINK | F_SEAL_SEAL;
        if (seals != want)
            FAIL("the memfd's seals are %#x, not %#x", seals, want);
        pap_ring_destroy(&r);
    }
    printf("ok: ring_under_128k_is_refused_and_seals_hold\n");
}

static void lying_size_is_refused(void)
{
    pap_ring r;
    if (pap_ring_create(&r, PAP_RING_MIN_BYTES) != 0)
        FAIL("cannot make a ring");
    peer p = start_peer(&r, PAP_RING_MIN_BYTES * 2);
    char line[256];
    read_line(&p, line, sizeof line);
    if (strncmp(line, "open refused", 12) != 0)
        FAIL("a ring said to be twice its size was opened: \"%s\"", line);
    stop_peer(&p);
    pap_ring_destroy(&r);
    printf("ok: size_lie_is_refused\n");
}

int main(int argc, char **argv)
{
    if (argc != 2) {
        fprintf(stderr, "usage: pap-qt-ring-check RING_PEER\n");
        return 2;
    }
    peer_path = argv[1];
    signal(SIGPIPE, SIG_IGN);
    setvbuf(stdout, NULL, _IOLBF, 0);

    sizes_are_checked();
    lying_size_is_refused();

    pap_ring r;
    if (pap_ring_create(&r, PAP_RING_MIN_BYTES) != 0)
        FAIL("cannot make a ring");
    peer p = start_peer(&r, PAP_RING_MIN_BYTES);
    char line[256];
    read_line(&p, line, sizeof line);
    if (strcmp(line, "open ok") != 0)
        FAIL("the Rust consumer refused the C ring: \"%s\"", line);
    pap_ring_close_memfd(&r);
    printf("ok: rust_consumer_opens_the_c_ring\n");

    /* Many small and middling frames, so positions wrap the data area many
     * times and records meet its end at every offset (pads). */
    static sent s;
    size_t total = 0;
    for (int round = 0; round < 300; round++) {
        int k = 1 + (int)(next_random() % 12);
        for (int i = 0; i < k; i++) {
            size_t len = PAP_RING_HEADER_LEN + (size_t)(next_random() % 3000);
            unsigned char *f = make_frame(len);
            pap_ring_outcome o = pap_ring_write(&r, f, len);
            if (o != PAP_RING_WRITTEN)
                FAIL("round %d: a %zu-byte frame in a drained ring was not written (%d)", round,
                     len, (int)o);
            note(&s, f, len);
            total += len;
            free(f);
        }
        expect(&p, &s, 0, "in order");
    }
    if (total < 8 * r.cap)
        FAIL("only %zu bytes went through a %llu-byte data area", total,
             (unsigned long long)r.cap);
    printf("ok: frames_come_out_in_order_across_wraps\n");

    /* Largest parts: one fits, the next is Full with the flags unchanged,
     * and after a drain the same part goes in. A 300 KB snapshot crosses
     * the ring that way without a resync. */
    size_t part = PAP_RING_MAX_FRAME_BYTES;
    size_t parts = 5, written = 0, fulls = 0;
    unsigned char *pf[5];
    for (size_t i = 0; i < parts; i++)
        pf[i] = make_frame(part);
    while (written < parts) {
        pap_ring_outcome o = pap_ring_write_part(&r, pf[written], part);
        if (o == PAP_RING_WRITTEN) {
            note(&s, pf[written], part);
            written++;
            continue;
        }
        if (o != PAP_RING_FULL)
            FAIL("part %zu was %d, not written or full", written, (int)o);
        if (pap_ring_flags(&r) & PAP_RING_FLAG_RESYNC)
            FAIL("a full part set the resync flag");
        fulls++;
        if (fulls > 4 * parts)
            FAIL("parts stay full after drains");
        expect(&p, &s, 0, "parts");
    }
    expect(&p, &s, 0, "parts");
    if (fulls == 0)
        FAIL("five largest parts never filled a 128 KiB ring");
    for (size_t i = 0; i < parts; i++)
        free(pf[i]);
    printf("ok: full_ring_refuses_a_part_without_resync_and_a_300k_snapshot_crosses\n");

    /* A diff with no room is dropped: the flag says resync, the frames
     * already in come out, and the ring works on after the drain. */
    size_t dropped_at = 0;
    for (int i = 0; i < 1000; i++) {
        size_t len = 4000;
        unsigned char *f = make_frame(len);
        pap_ring_outcome o = pap_ring_write(&r, f, len);
        if (o == PAP_RING_WRITTEN) {
            note(&s, f, len);
        } else if (o == PAP_RING_DROPPED) {
            dropped_at = (size_t)i + 1;
            free(f);
            break;
        } else {
            FAIL("write answered %d", (int)o);
        }
        free(f);
    }
    if (!dropped_at)
        FAIL("a ring that is never drained took 1000 frames of 4000 bytes");
    if (!(pap_ring_flags(&r) & PAP_RING_FLAG_RESYNC))
        FAIL("a dropped frame did not set the resync flag");
    expect(&p, &s, 1, "after a drop");
    unsigned char *f = make_frame(100);
    if (pap_ring_write(&r, f, 100) != PAP_RING_WRITTEN)
        FAIL("the ring took nothing after a drop and a drain");
    note(&s, f, 100);
    free(f);
    expect(&p, &s, 0, "after a resync");
    printf("ok: full_ring_drops_and_sets_resync_never_blocks\n");

    /* Lengths no frame can have are dropped, never written. */
    unsigned char *big = make_frame(PAP_RING_MAX_FRAME_BYTES + 1);
    if (pap_ring_write(&r, big, PAP_RING_HEADER_LEN - 1) != PAP_RING_DROPPED)
        FAIL("a frame shorter than a header was not dropped");
    if (pap_ring_write_part(&r, big, PAP_RING_MAX_FRAME_BYTES + 1) != PAP_RING_DROPPED)
        FAIL("a part over the largest frame was not dropped");
    free(big);
    expect(&p, &s, 1, "bad lengths");
    printf("ok: frames_of_no_allowed_length_are_dropped\n");

    stop_peer(&p);
    pap_ring_destroy(&r);
    printf("ok: all\n");
    return 0;
}
