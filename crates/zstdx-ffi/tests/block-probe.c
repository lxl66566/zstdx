/* Pins the reference contract behind the block-level family's verdict
 * (docs/src/dev/ffi.md, docs/src/dev/review/ffiparity.md).
 *
 * The layer exports none of the family but `ZSTD_getBlockSize`, so this
 * probe builds against the pinned reference tree only and runs from
 * tests/run-c.sh. It records why each entry stays out:
 *  - `compressBlock` needs a `ZSTD_compressBegin*` priming, which the layer
 *    does not ship; no shipped init entry primes it, and the unbegun gates
 *    are the reference's only deterministic answers.
 *  - `decompressBlock` needs a `ZSTD_decompressBegin*` priming: `createDCtx`
 *    initializes no entropy tables and leaves the repcodes zeroed, so the
 *    unbegun answer is not a contract. Every decode cell below runs on a
 *    begun context.
 *  - `insertBlock` only records history for a following `decompressBlock`.
 *  - `generateSequences` drives `compress2` itself, so its contract is a
 *    parse dump plus the incompressible-block failure, not a stage gate.
 *
 * Re-run this probe when the reference tree moves or the begin family lands. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#define ZSTD_DISABLE_DEPRECATE_WARNINGS
#include "zstd.h"

static int failures = 0;

#define CHECK(cond, ...)                                                       \
    do {                                                                       \
        if (!(cond)) {                                                         \
            printf("FAIL %s:%d: ", __FILE__, __LINE__);                        \
            printf(__VA_ARGS__);                                               \
            printf("\n");                                                      \
            failures++;                                                        \
        }                                                                      \
    } while (0)

/* Deterministic pseudo-random bytes: incompressible at every level row. */
static unsigned long long rng_state = 0x9e3779b97f4a7c15ULL;
static unsigned rnd(void) {
    rng_state = rng_state * 6364136223846793005ULL + 1442695040888963407ULL;
    return (unsigned)(rng_state >> 33);
}

/* Word soup: compressible and cross-block matchable. */
static void make_text(unsigned char *b, size_t n) {
    static const char *w[] = {"the ", "quick ", "brown ", "fox ", "jumps ", "over ", "lazy ",
                              "dog ", "zstd ", "block ", "window ", "match ", "literal ",
                              "sequence ", "entropy "};
    size_t p = 0;
    unsigned s = 12345;
    while (p < n) {
        s = s * 1103515245 + 12345;
        const char *x = w[(s >> 16) % 15];
        size_t l = strlen(x);
        for (size_t i = 0; i < l && p < n; i++) b[p++] = (unsigned char)x[i];
    }
}

static int error_code(size_t r) {
    return ZSTD_isError(r) ? (int)ZSTD_getErrorCode(r) : 0;
}

/* An unbegun CCtx answers two deterministic codes: the block-size gate
 * (`appliedParams` is zeroed, so any positive input is srcSize_wrong) and
 * the stage gate (an empty input reaches `compressContinue` first).
 * `ZSTD_initCStream` stores parameters only; it primes no block state. */
static void test_unbegun_compress(void) {
    static unsigned char src[131072];
    static unsigned char dst[1 << 20];
    make_text(src, sizeof src);

    ZSTD_CCtx *c = ZSTD_createCCtx();
    CHECK(ZSTD_getBlockSize(c) == 0, "fresh getBlockSize");
    CHECK(error_code(ZSTD_compressBlock(c, dst, sizeof dst, src, 0)) == ZSTD_error_stage_wrong,
          "empty block on an unbegun context");
    CHECK(error_code(ZSTD_compressBlock(c, dst, sizeof dst, src, 1)) == ZSTD_error_srcSize_wrong,
          "one byte on an unbegun context");
    CHECK(ZSTD_initCStream(c, 3) == 0, "initCStream");
    CHECK(ZSTD_getBlockSize(c) == 0, "initCStream primes no block state");
    CHECK(error_code(ZSTD_compressBlock(c, dst, sizeof dst, src, 1)) == ZSTD_error_srcSize_wrong,
          "one byte after initCStream");
    CHECK(error_code(ZSTD_compressBlock(c, dst, sizeof dst, src, 0)) == ZSTD_error_stage_wrong,
          "empty block after initCStream");
    ZSTD_freeCCtx(c);
}

/* After `compressBegin` the entry writes a bare block body: no block header,
 * 0 when the block does not compress, dstSize_tooSmall under a short target.
 * Decoding the bodies in order on one begun DCtx restores them byte-exact. */
static void test_begun_compress(void) {
    static unsigned char src[131072];
    static unsigned char noise[131072];
    static unsigned char body[1 << 20];
    static unsigned char sink[1 << 20];
    static unsigned char out[1 << 20];
    make_text(src, sizeof src);
    for (size_t i = 0; i < sizeof noise; i++) noise[i] = (unsigned char)rnd();

    ZSTD_CCtx *c = ZSTD_createCCtx();
    CHECK(ZSTD_compressBegin(c, 3) == 0, "compressBegin");
    CHECK(ZSTD_getBlockSize(c) == 131072, "begun getBlockSize %zu", ZSTD_getBlockSize(c));
    size_t const b1 = ZSTD_compressBlock(c, body, sizeof body, src, 3000);
    CHECK(!ZSTD_isError(b1) && b1 > 0, "block body %s", ZSTD_getErrorName(b1));
    size_t const b2 = ZSTD_compressBlock(c, body + b1, sizeof body - b1, src + 3000, 3000);
    CHECK(!ZSTD_isError(b2) && b2 > 0, "second block body %s", ZSTD_getErrorName(b2));
    CHECK(error_code(ZSTD_compressBlock(c, sink, 8, src + 6000, 3000))
              == ZSTD_error_dstSize_tooSmall,
          "short target");
    CHECK(ZSTD_compressBlock(c, sink, sizeof sink, noise, sizeof noise) == 0,
          "an incompressible block answers 0");
    CHECK(ZSTD_compressBlock(c, sink, sizeof sink, src, 0) == 0, "an empty block answers 0");
    ZSTD_freeCCtx(c);

    ZSTD_DCtx *d = ZSTD_createDCtx();
    CHECK(ZSTD_decompressBegin(d) == 0, "decompressBegin");
    size_t const r1 = ZSTD_decompressBlock(d, out, sizeof out, body, b1);
    size_t const r2 = ZSTD_decompressBlock(d, out + r1, sizeof out - r1, body + b1, b2);
    CHECK(r1 + r2 == 6000 && memcmp(out, src, 6000) == 0,
          "bare bodies roundtrip %s", ZSTD_getErrorName(r1));
    ZSTD_freeDCtx(d);
}

/* The decode contract on a begun DCtx, over one block body of a real frame:
 * the body decodes, a short target is dstSize_tooSmall, an empty body is
 * corruption, an oversized source is srcSize_wrong, and a stored (raw) body
 * is corruption. `insertBlock` echoes its block size on any context. */
static void test_decompress_contract(void) {
    static unsigned char src[262144];
    static unsigned char frame[1 << 20];
    static unsigned char out[1 << 20];
    make_text(src, sizeof src);

    size_t const cs = ZSTD_compress(frame, sizeof frame, src, sizeof src, 3);
    CHECK(!ZSTD_isError(cs), "frame compress %s", ZSTD_getErrorName(cs));
    ZSTD_frameHeader fh;
    CHECK(ZSTD_getFrameHeader(&fh, frame, cs) == 0, "frame header");
    unsigned const h = frame[fh.headerSize] | (frame[fh.headerSize + 1] << 8)
                     | (frame[fh.headerSize + 2] << 16);
    CHECK(((h >> 1) & 3) == 2, "first frame block is compressed");
    unsigned char const *const body = frame + fh.headerSize + 3;
    size_t const nb = h >> 3;

    ZSTD_DCtx *d = ZSTD_createDCtx();
    CHECK(ZSTD_insertBlock(d, body, nb) == nb, "insertBlock echoes its size");
    CHECK(ZSTD_decompressBegin(d) == 0, "decompressBegin");
    size_t const r = ZSTD_decompressBlock(d, out, sizeof out, body, nb);
    CHECK(r == 131072 && memcmp(out, src, r) == 0, "body decode %s", ZSTD_getErrorName(r));
    /* The second call sees the first output as history, so it needs its own
     * target: decode the same body again with a fresh begun context. */
    ZSTD_DCtx *e = ZSTD_createDCtx();
    CHECK(ZSTD_decompressBegin(e) == 0, "decompressBegin");
    CHECK(error_code(ZSTD_decompressBlock(e, out, 4, body, nb)) == ZSTD_error_dstSize_tooSmall,
          "short target");
    CHECK(error_code(ZSTD_decompressBlock(e, out, sizeof out, body, 0))
              == ZSTD_error_corruption_detected,
          "empty body");
    CHECK(error_code(ZSTD_decompressBlock(e, out, sizeof out, body, 131073))
              == ZSTD_error_srcSize_wrong,
          "oversized body");
    CHECK(error_code(ZSTD_decompressBlock(e, out, sizeof out, src, 1000))
              == ZSTD_error_corruption_detected,
          "a stored body is not compressed data");
    ZSTD_freeDCtx(e);
    ZSTD_freeDCtx(d);
}

/* Frame blocks decoded in order on one begun context: compressed bodies
 * through `decompressBlock`, stored ones through `insertBlock`. */
static void test_block_walk(void) {
    static unsigned char src[262144];
    static unsigned char frame[1 << 20];
    static unsigned char out[1 << 20];
    make_text(src, sizeof src);

    size_t const cs = ZSTD_compress(frame, sizeof frame, src, sizeof src, 3);
    CHECK(!ZSTD_isError(cs), "frame compress %s", ZSTD_getErrorName(cs));
    ZSTD_frameHeader fh;
    CHECK(ZSTD_getFrameHeader(&fh, frame, cs) == 0, "frame header");

    size_t off = fh.headerSize;
    size_t written = 0;
    size_t blocks = 0;
    ZSTD_DCtx *d = ZSTD_createDCtx();
    CHECK(ZSTD_decompressBegin(d) == 0, "decompressBegin");
    while (off + 3 <= cs) {
        unsigned const h = frame[off] | (frame[off + 1] << 8) | (frame[off + 2] << 16);
        unsigned const last = h & 1;
        unsigned const type = (h >> 1) & 3;
        unsigned const size = h >> 3;
        if (type == 2) {
            size_t const r = ZSTD_decompressBlock(d, out + written, sizeof out - written,
                                                  frame + off + 3, size);
            CHECK(!ZSTD_isError(r), "block %zu %s", blocks, ZSTD_getErrorName(r));
            if (ZSTD_isError(r)) break;
            written += r;
        } else if (type == 0) {
            memcpy(out + written, frame + off + 3, size);
            written += ZSTD_insertBlock(d, out + written, size);
        } else {
            CHECK(0, "block %zu has type %u", blocks, type);
            break;
        }
        off += 3 + size;
        blocks++;
        if (last) break;
    }
    ZSTD_freeDCtx(d);
    CHECK(blocks > 1, "the walk crosses %zu blocks", blocks);
    CHECK(written == sizeof src && memcmp(out, src, written) == 0,
          "block walk wrote %zu of %zu", written, sizeof src);
}

/* `generateSequences` drives compress2 on a fresh context, so its failure
 * modes are parse dumps and incompressible blocks, not a stage gate. Each
 * block closes with a delimiter sequence, so the sum of ll + ml is the
 * source size. */
static void test_generate_sequences(void) {
    static unsigned char src[4096];
    make_text(src, sizeof src);
    size_t const bound = ZSTD_sequenceBound(sizeof src);
    ZSTD_Sequence *seqs = (ZSTD_Sequence *)calloc(bound, sizeof *seqs);
    CHECK(seqs != NULL, "sequence array");
    if (seqs == NULL) return;

    ZSTD_CCtx *c = ZSTD_createCCtx();
    size_t const n = ZSTD_generateSequences(c, seqs, bound, src, sizeof src);
    CHECK(!ZSTD_isError(n) && n > 0 && n <= bound, "generateSequences %s",
          ZSTD_getErrorName(n));
    size_t sum = 0;
    for (size_t i = 0; i < n && !ZSTD_isError(n); i++) {
        sum += seqs[i].litLength + seqs[i].matchLength;
        CHECK(seqs[i].matchLength != 0 || seqs[i].offset == 0, "delimiter %zu", i);
    }
    CHECK(sum == sizeof src, "sequences cover %zu of %zu", sum, sizeof src);
    ZSTD_freeCCtx(c);
    free(seqs);
}

int main(void) {
    test_unbegun_compress();
    test_begun_compress();
    test_decompress_contract();
    test_block_walk();
    test_generate_sequences();
    printf(failures ? "block probe FAILED (%d)\n" : "block probe OK (%d failures)\n", failures);
    return failures ? 1 : 0;
}
