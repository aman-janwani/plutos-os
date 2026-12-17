/* SPDX-License-Identifier: Apache-2.0
 * Copyright 2026 Plutos OS contributors.
 *
 * The producer side of a PAP ring, in C: the same layout and rules as
 * core/pap-schema/src/ring.rs (RingProducer), which is the reference. The
 * cc-test desktop/docker/cc-tests/t_pap_qt.sh checks this one against the
 * Rust RingConsumer (qt_ring_reads_in_rust_consumer).
 *
 * The memfd is `size` bytes, a power of two from PAP_RING_MIN_BYTES to
 * PAP_RING_MAX_BYTES, sealed with F_SEAL_GROW | F_SEAL_SHRINK | F_SEAL_SEAL.
 * Page 0 holds the control block (head u64 at 0, tail u64 at 8, flags u32 at
 * 16, dropped u32 at 20, version u32 at 24); the data area is the rest. A
 * record is [u32 len, little-endian][frame][zero pad to 8], and never wraps:
 * a length of PAP_RING_PAD means "the rest of the data area is padding".
 *
 * Linux only (memfd, eventfd). Single producer: one thread writes.
 */
#ifndef PAP_QT_RING_H
#define PAP_QT_RING_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* The smallest ring: it always holds one largest snapshot part. */
#define PAP_RING_MIN_BYTES (128u * 1024u)
/* The largest ring a consumer accepts. */
#define PAP_RING_MAX_BYTES (4u * 1024u * 1024u)
/* The default ring per surface; PLUTOS_PAP_RING_BYTES overrides it. */
#define PAP_RING_DEFAULT_BYTES (256u * 1024u)
/* A frame's fixed header (pap_schema::HEADER_LEN). */
#define PAP_RING_HEADER_LEN 28u
/* The largest frame body (pap_schema::MAX_PART_BYTES). */
#define PAP_RING_MAX_PART_BYTES (64u * 1024u)
/* The largest frame a ring carries: a header and a largest part. */
#define PAP_RING_MAX_FRAME_BYTES (PAP_RING_HEADER_LEN + PAP_RING_MAX_PART_BYTES)
/* Bit 0 of flags: a frame was dropped; the consumer must resync. */
#define PAP_RING_FLAG_RESYNC 1u

/* The control block's byte offsets (pap_schema::ring::layout). */
#define PAP_RING_AT_HEAD 0u
#define PAP_RING_AT_TAIL 8u
#define PAP_RING_AT_FLAGS 16u
#define PAP_RING_AT_DROPPED 20u
#define PAP_RING_AT_VERSION 24u
#define PAP_RING_CONTROL 64u
#define PAP_RING_DATA 4096u
#define PAP_RING_VERSION 1u
#define PAP_RING_PAD 0xFFFFFFFFu

/* What became of a frame (pap_schema::ring::WriteOutcome). */
typedef enum pap_ring_outcome {
    /* It is in the ring and the consumer has been woken. */
    PAP_RING_WRITTEN = 0,
    /* No room for a snapshot part: nothing written, flags unchanged. Retry
     * the same part after the consumer drains. */
    PAP_RING_FULL = 1,
    /* The frame is lost (no room, or its length is out of bounds); the
     * resync flag is set. Write a full snapshot next. */
    PAP_RING_DROPPED = 2,
} pap_ring_outcome;

typedef struct pap_ring {
    unsigned char *map; /* the whole memfd, read-write */
    size_t size;        /* the memfd's size */
    uint64_t head;      /* the producer's own head */
    uint64_t cap;       /* the data area's length */
    int memfd;          /* -1 once handed over and closed */
    int wake;           /* the eventfd the consumer waits on */
} pap_ring;

/* Whether `size` is an allowed ring size. */
int pap_ring_valid_size(size_t size);

/* Makes a ring of `size` bytes: a sealed memfd and a non-blocking eventfd,
 * both close-on-exec. Returns 0, or a negative errno (-EINVAL for a size
 * that is not allowed) with *r left closed. Hand r->memfd and r->wake to the
 * compositor (set_ring), then call pap_ring_close_memfd. */
int pap_ring_create(pap_ring *r, size_t size);

/* Closes the producer's copy of the memfd (the mapping stays). */
void pap_ring_close_memfd(pap_ring *r);

/* Unmaps and closes everything. Safe on a ring that failed to create. */
void pap_ring_destroy(pap_ring *r);

/* Writes a diff, text delta, settle or invoke-result frame. With no room it
 * drops the frame and sets the resync flag; it never blocks. */
pap_ring_outcome pap_ring_write(pap_ring *r, const void *frame, size_t len);

/* Writes a snapshot part (or a text delta inside a part sequence). With no
 * room it answers PAP_RING_FULL and changes nothing (it may have padded to
 * the end of the data area, which carries no frame). A part whose length can
 * never fit is PAP_RING_DROPPED, as for pap_ring_write. */
pap_ring_outcome pap_ring_write_part(pap_ring *r, const void *frame, size_t len);

/* The flags word as the consumer last left it (for tests). */
uint32_t pap_ring_flags(const pap_ring *r);

#ifdef __cplusplus
}
#endif

#endif
