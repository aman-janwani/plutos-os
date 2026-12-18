/* SPDX-License-Identifier: Apache-2.0
 * Copyright 2026 Plutos OS contributors.
 *
 * The PAP ring's producer side; see ring.h. Every rule here mirrors
 * RingProducer in core/pap-schema/src/ring.rs: keep the two in step.
 */
#define _GNU_SOURCE
#include "ring.h"

#include <endian.h>
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/eventfd.h>
#include <sys/mman.h>
#include <unistd.h>

#define SEALS (F_SEAL_GROW | F_SEAL_SHRINK | F_SEAL_SEAL)

int pap_ring_valid_size(size_t size)
{
    return size >= PAP_RING_MIN_BYTES && size <= PAP_RING_MAX_BYTES && (size & (size - 1)) == 0;
}

static int frame_len_ok(size_t len)
{
    return len >= PAP_RING_HEADER_LEN && len <= PAP_RING_MAX_FRAME_BYTES;
}

/* A record's size: the length word and the frame, rounded up to 8. */
static uint64_t record_len(size_t frame_len)
{
    return ((uint64_t)frame_len + 4u + 7u) & ~(uint64_t)7u;
}

static uint64_t *ctl64(const pap_ring *r, unsigned at)
{
    return (uint64_t *)(void *)(r->map + at);
}

static uint32_t *ctl32(const pap_ring *r, unsigned at)
{
    return (uint32_t *)(void *)(r->map + at);
}

static void close_quietly(int *fd)
{
    if (*fd >= 0) {
        close(*fd);
        *fd = -1;
    }
}

int pap_ring_create(pap_ring *r, size_t size)
{
    memset(r, 0, sizeof *r);
    r->memfd = -1;
    r->wake = -1;
    if (!pap_ring_valid_size(size))
        return -EINVAL;
    int err;
    r->memfd = memfd_create("pap-ring", MFD_CLOEXEC | MFD_ALLOW_SEALING);
    if (r->memfd < 0)
        goto fail;
    if (ftruncate(r->memfd, (off_t)size) != 0)
        goto fail;
    if (fcntl(r->memfd, F_ADD_SEALS, SEALS) != 0)
        goto fail;
    void *p = mmap(NULL, size, PROT_READ | PROT_WRITE, MAP_SHARED, r->memfd, 0);
    if (p == MAP_FAILED)
        goto fail;
    r->map = p;
    r->size = size;
    r->cap = size - PAP_RING_DATA;
    r->head = 0;
    __atomic_store_n(ctl32(r, PAP_RING_AT_VERSION), PAP_RING_VERSION, __ATOMIC_RELEASE);
    r->wake = eventfd(0, EFD_CLOEXEC | EFD_NONBLOCK);
    if (r->wake < 0)
        goto fail;
    return 0;
fail:
    err = errno ? -errno : -EIO;
    pap_ring_destroy(r);
    return err;
}

void pap_ring_close_memfd(pap_ring *r)
{
    close_quietly(&r->memfd);
}

void pap_ring_destroy(pap_ring *r)
{
    if (r->map) {
        munmap(r->map, r->size);
        r->map = NULL;
    }
    close_quietly(&r->memfd);
    close_quietly(&r->wake);
}

static void signal_consumer(const pap_ring *r)
{
    /* A full counter (the consumer never reads) is EAGAIN: ignored, as the
     * consumer is already woken. */
    uint64_t one = 1;
    ssize_t n = write(r->wake, &one, sizeof one);
    (void)n;
}

static void put_u32(pap_ring *r, uint64_t pos, uint32_t le)
{
    uint64_t off = pos % r->cap;
    /* Positions are multiples of 8 and so is the data area's length, so
     * the word lies inside the area, 4-aligned. */
    volatile uint32_t *w = (volatile uint32_t *)(void *)(r->map + PAP_RING_DATA + off);
    *w = le;
}

/* Puts one record in the ring; 0 when it is invalid or doesn't fit. */
static int push(pap_ring *r, const void *frame, size_t len)
{
    if (!r->map || !frame_len_ok(len))
        return 0;
    uint64_t rec = record_len(len);
    uint64_t tail = __atomic_load_n(ctl64(r, PAP_RING_AT_TAIL), __ATOMIC_ACQUIRE);
    uint64_t used = r->head - tail; /* wrapping, as the Rust one */
    /* A tail ahead of the head, or too far behind, is not a consumer's:
     * treat the ring as full rather than trust it. */
    if (used > r->cap)
        return 0;
    uint64_t free_bytes = r->cap - used;
    uint64_t contiguous = r->cap - r->head % r->cap;
    if (rec > contiguous) {
        if (free_bytes < contiguous)
            return 0;
        /* Pad to the end now, even if the record won't fit after it: once
         * the consumer passes the pad the whole area is free. */
        put_u32(r, r->head, htole32(PAP_RING_PAD));
        r->head += contiguous;
        __atomic_store_n(ctl64(r, PAP_RING_AT_HEAD), r->head, __ATOMIC_RELEASE);
        /* Wake the consumer for the pad alone, so a retry can succeed. */
        signal_consumer(r);
        free_bytes -= contiguous;
    }
    if (rec > free_bytes)
        return 0;
    uint64_t off = r->head % r->cap;
    put_u32(r, r->head, htole32((uint32_t)len));
    unsigned char *dst = r->map + PAP_RING_DATA + off + 4;
    memcpy(dst, frame, len);
    /* Zero the pad bytes to the record's end. */
    memset(dst + len, 0, (size_t)(rec - 4 - len));
    r->head += rec;
    __atomic_store_n(ctl64(r, PAP_RING_AT_HEAD), r->head, __ATOMIC_RELEASE);
    signal_consumer(r);
    return 1;
}

static pap_ring_outcome drop_frame(pap_ring *r)
{
    if (r->map) {
        __atomic_fetch_add(ctl32(r, PAP_RING_AT_DROPPED), 1u, __ATOMIC_RELAXED);
        /* Release: a consumer that sees a head stored after this sees it. */
        __atomic_fetch_or(ctl32(r, PAP_RING_AT_FLAGS), PAP_RING_FLAG_RESYNC, __ATOMIC_RELEASE);
        signal_consumer(r);
    }
    return PAP_RING_DROPPED;
}

pap_ring_outcome pap_ring_write(pap_ring *r, const void *frame, size_t len)
{
    return push(r, frame, len) ? PAP_RING_WRITTEN : drop_frame(r);
}

pap_ring_outcome pap_ring_write_part(pap_ring *r, const void *frame, size_t len)
{
    if (!frame_len_ok(len))
        return drop_frame(r);
    return push(r, frame, len) ? PAP_RING_WRITTEN : PAP_RING_FULL;
}

uint32_t pap_ring_flags(const pap_ring *r)
{
    if (!r->map)
        return 0;
    return __atomic_load_n(ctl32(r, PAP_RING_AT_FLAGS), __ATOMIC_ACQUIRE);
}
