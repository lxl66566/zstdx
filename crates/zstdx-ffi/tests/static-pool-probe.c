/* Pins the reference contract behind the static-workspace and thread-pool
 * verdicts (docs/src/dev/ffi.md, docs/src/dev/review/ffiparity.md).
 *
 * The layer exports only `ZSTD_CCtx_refThreadPool` (the NULL re-attach), so
 * this probe builds against the pinned reference tree only and runs from
 * tests/run-c.sh. It records why the remaining entries stay out:
 *  - The `initStatic*` entries emplace the object's whole working arena in
 *    caller memory: init reserves its tmp workspace and block states out of
 *    the buffer, `sizeof` reports the buffer size, a dictionary copy and
 *    `nbWorkers` are refused with `memory_allocation` / `parameter_unsupported`,
 *    and `free` answers `memory_allocation` because there is nothing to free.
 *    This layer's contexts, dictionaries and streams own heap state created
 *    when a frame opens.
 *  - `ZSTD_createThreadPool` / `ZSTD_freeThreadPool` are not built into the
 *    single-thread reference archive (run-c.sh checks the archive), so the
 *    only pool value this configuration can hold is NULL.
 *
 * Re-run this probe when the reference tree moves or an arena seam lands. */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef ZSTD_STATIC_LINKING_ONLY
#define ZSTD_STATIC_LINKING_ONLY
#endif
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

/* sizeof(ZSTD_CCtx) in the pinned baseline build (docs/src/dev/ffi.md's
 * estimate constants). */
#define REF_CCtx_SIZE 5280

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

static int error_code(size_t r) { return ZSTD_isError(r) ? (int)ZSTD_getErrorCode(r) : 0; }

/* Smallest workspace the entry accepts: `initStaticCCtx` wants strictly more
 * than `sizeof(ZSTD_CCtx)` plus the tmp/block-state reservations, so a buffer
 * sized to the bare struct is refused. Sizes below the minimum are the only
 * refused ones, so the predicate is monotonic and bisects. */
static size_t min_static_workspace(unsigned char *ws, size_t cap, int is_dctx) {
    size_t lo = 8, hi = cap;
    while (lo < hi) {
        size_t const mid = lo + (hi - lo) / 2;
        void *r = is_dctx ? (void *)ZSTD_initStaticDCtx(ws, mid) : (void *)ZSTD_initStaticCCtx(ws, mid);
        if (r != NULL) hi = mid;
        else lo = mid + 1;
    }
    return lo;
}

static void test_static_cctx(unsigned char *src, size_t src_size) {
    size_t const cap = 1 << 20;
    unsigned char *ws = aligned_alloc(8, cap);
    unsigned char *out_static = malloc(cap);
    unsigned char *out_dyn = malloc(cap);
    unsigned char dict[256];
    make_text(dict, sizeof dict);

    size_t const min = min_static_workspace(ws, cap, 0);
    printf("initStaticCCtx: minimum accepted workspace %zu, estimateCCtxSize(3) %zu\n",
           min, ZSTD_estimateCCtxSize(3));
    CHECK(min > REF_CCtx_SIZE, "minimum %zu does not clear the bare struct size %d",
          min, REF_CCtx_SIZE);
    CHECK(ZSTD_initStaticCCtx(ws, min - 1) == NULL, "one byte short was accepted");

    ZSTD_CCtx *st = ZSTD_initStaticCCtx(ws, min);
    CHECK(st == (ZSTD_CCtx *)ws, "init did not return the workspace address");
    printf("initStaticCCtx: sizeof_CCtx(static) %zu, free %s\n",
           ZSTD_sizeof_CCtx(st), ZSTD_getErrorName(ZSTD_freeCCtx(st)));
    CHECK(ZSTD_sizeof_CCtx(st) == min, "sizeof readback %zu != workspace %zu",
          ZSTD_sizeof_CCtx(st), min);
    CHECK(error_code(ZSTD_freeCCtx(st)) == ZSTD_error_memory_allocation,
          "free of a static cctx did not refuse");

    /* The context is still live after the refused free. The minimum buffer
     * is a frame budget, not a struct budget: a frame that needs more arena
     * errors out instead of growing. */
    st = ZSTD_initStaticCCtx(ws, min);
    size_t const small = ZSTD_compress2(st, out_static, cap, src, src_size);
    printf("initStaticCCtx: compress2 of %zu bytes on the minimum workspace: %s\n",
           src_size, ZSTD_isError(small) ? ZSTD_getErrorName(small) : "ok");
    CHECK(error_code(small) == ZSTD_error_memory_allocation,
          "a frame past the minimum workspace budget was not refused");

    /* A workspace sized by estimateCCtxSize runs the same frame. */
    size_t const est = ZSTD_estimateCCtxSize(3);
    unsigned char *big = aligned_alloc(8, (est + 7) & ~(size_t)7);
    st = ZSTD_initStaticCCtx(big, est);
    CHECK(st == (ZSTD_CCtx *)big, "estimate-sized init did not return the workspace address");
    CHECK(ZSTD_sizeof_CCtx(st) == est, "estimate sizeof readback %zu != %zu",
          ZSTD_sizeof_CCtx(st), est);
    ZSTD_CCtx *dyn = ZSTD_createCCtx();
    CHECK(ZSTD_CCtx_setParameter(st, ZSTD_c_compressionLevel, 3) == 3, "level set failed");
    CHECK(ZSTD_CCtx_setParameter(dyn, ZSTD_c_compressionLevel, 3) == 3, "level set failed");
    /* The static buffer is not run through `ZSTD_CCtx_reset`, so its
     * requested-params bag stays zeroed: the content-size flag defaults off,
     * unlike a dynamic context. */
    size_t const a0 = ZSTD_compress2(st, out_static, cap, src, src_size);
    size_t const b0 = ZSTD_compress2(dyn, out_dyn, cap, src, src_size);
    printf("initStaticCCtx: fresh content size static %llu, dynamic %llu\n",
           ZSTD_getFrameContentSize(out_static, a0), ZSTD_getFrameContentSize(out_dyn, b0));
    CHECK(ZSTD_getFrameContentSize(out_static, a0) == ZSTD_CONTENTSIZE_UNKNOWN &&
              ZSTD_getFrameContentSize(out_dyn, b0) == src_size,
          "the static context's zeroed default bag did not show up in the frame header");
    CHECK(ZSTD_CCtx_setParameter(st, ZSTD_c_contentSizeFlag, 1) == 1, "flag set failed");
    CHECK(ZSTD_CCtx_setParameter(dyn, ZSTD_c_contentSizeFlag, 1) == 1, "flag set failed");
    size_t const a = ZSTD_compress2(st, out_static, cap, src, src_size);
    size_t const b = ZSTD_compress2(dyn, out_dyn, cap, src, src_size);
    CHECK(!ZSTD_isError(a) && a == b && memcmp(out_static, out_dyn, a) == 0,
          "static and dynamic compress2 differ");

    /* The rest of the state has no room in the caller's buffer. */
    CHECK(error_code(ZSTD_CCtx_setParameter(st, ZSTD_c_nbWorkers, 2)) ==
              ZSTD_error_parameter_unsupported, "nbWorkers on a static cctx was not refused");
    CHECK(error_code(ZSTD_CCtx_loadDictionary(st, dict, sizeof dict)) ==
              ZSTD_error_memory_allocation, "dictionary copy on a static cctx was not refused");

    ZSTD_freeCCtx(dyn);
    free(big);
    free(out_dyn);
    free(out_static);
    free(ws);
}

static void test_static_dctx(unsigned char *src, size_t src_size) {
    size_t const cap = 1 << 20;
    unsigned char *ws = aligned_alloc(8, cap);
    unsigned char *frame = malloc(cap);
    unsigned char *out = malloc(cap);
    size_t const frame_size = ZSTD_compress(frame, cap, src, src_size, 3);

    size_t const bare = ZSTD_estimateDCtxSize();
    CHECK(ZSTD_initStaticDCtx(ws + 1, bare) == NULL, "misaligned workspace was accepted");
    CHECK(ZSTD_initStaticDCtx(ws, bare - 1) == NULL, "undersized workspace was accepted");
    ZSTD_DCtx *st = ZSTD_initStaticDCtx(ws, bare);
    CHECK(st == (ZSTD_DCtx *)ws, "init did not return the workspace address");
    printf("initStaticDCtx: sizeof_DCtx(static) %zu, free %s\n",
           ZSTD_sizeof_DCtx(st), ZSTD_getErrorName(ZSTD_freeDCtx(st)));
    CHECK(ZSTD_sizeof_DCtx(st) == bare, "sizeof readback %zu != workspace %zu",
          ZSTD_sizeof_DCtx(st), bare);
    CHECK(error_code(ZSTD_freeDCtx(st)) == ZSTD_error_memory_allocation,
          "free of a static dctx did not refuse");

    /* One-shot decode needs no staging buffer and runs from the caller's
     * struct alone. */
    st = ZSTD_initStaticDCtx(ws, bare);
    size_t const d = ZSTD_decompressDCtx(st, out, cap, frame, frame_size);
    CHECK(d == src_size && memcmp(out, src, src_size) == 0, "one-shot static decode differs");

    /* The staged path's in/out buffers come out of the workspace; the bare
     * struct leaves no room for them. */
    {
        ZSTD_inBuffer in = {frame, frame_size, 0};
        ZSTD_outBuffer small = {out, 1024, 0};
        size_t const r = ZSTD_decompressStream(st, &small, &in);
        CHECK(error_code(r) == ZSTD_error_memory_allocation,
              "staged decode on a bare static dctx did not refuse: %s", ZSTD_getErrorName(r));
    }

    /* A stream-sized workspace covers them. */
    {
        size_t const stream_size = ZSTD_estimateDStreamSize(1 << 20);
        unsigned char *sws = aligned_alloc(8, (stream_size + 7) & ~(size_t)7);
        ZSTD_DCtx *sst = ZSTD_initStaticDCtx(sws, stream_size);
        ZSTD_inBuffer in = {frame, frame_size, 0};
        size_t pos = 0;
        size_t r = 1;
        while (r != 0 && pos < src_size) {
            ZSTD_outBuffer chunk = {out, pos + 1024, pos};
            r = ZSTD_decompressStream(sst, &chunk, &in);
            pos = chunk.pos;
            if (ZSTD_isError(r)) break;
        }
        CHECK(!ZSTD_isError(r), "streamed static decode failed: %s", ZSTD_getErrorName(r));
        CHECK(in.pos == frame_size && pos == src_size && memcmp(out, src, src_size) == 0,
              "streamed static decode differs (in %zu/%zu, out %zu/%zu)",
              in.pos, frame_size, pos, src_size);
        printf("initStaticDCtx: stream workspace %zu, sizeof_DCtx(static) %zu\n",
               stream_size, ZSTD_sizeof_DCtx(sst));
        free(sws);
    }

    free(out);
    free(frame);
    free(ws);
}

static void test_static_dicts(unsigned char *src, size_t src_size) {
    size_t const cap = 1 << 20;
    unsigned char *out = malloc(cap);
    unsigned char dict[256];
    make_text(dict, sizeof dict);
    ZSTD_compressionParameters const cp = ZSTD_getCParams(3, src_size, sizeof dict);

    /* CDict: the estimator sizes the workspace exactly. */
    size_t const copy_size = ZSTD_estimateCDictSize_advanced(sizeof dict, cp, ZSTD_dlm_byCopy);
    size_t const ref_size = ZSTD_estimateCDictSize_advanced(sizeof dict, cp, ZSTD_dlm_byRef);
    printf("initStaticCDict: byCopy %zu, byRef %zu (dict %zu)\n", copy_size, ref_size, sizeof dict);
    CHECK(ref_size < copy_size, "byRef did not save the content copy");
    unsigned char *cws = aligned_alloc(8, (copy_size + 7) & ~(size_t)7);
    CHECK(ZSTD_initStaticCDict(cws, copy_size - 1, dict, sizeof dict, ZSTD_dlm_byCopy,
                               ZSTD_dct_rawContent, cp) == NULL, "undersized cdict accepted");
    const ZSTD_CDict *scd = ZSTD_initStaticCDict(cws, copy_size, dict, sizeof dict,
                                                 ZSTD_dlm_byCopy, ZSTD_dct_rawContent, cp);
    CHECK(scd == (const ZSTD_CDict *)cws, "cdict init did not return the workspace address");
    CHECK(ZSTD_sizeof_CDict(scd) == copy_size, "cdict sizeof readback %zu != %zu",
          ZSTD_sizeof_CDict(scd), copy_size);
    ZSTD_CCtx *c = ZSTD_createCCtx();
    /* `initStaticCDict` uses the caller's cParams verbatim, where the
     * dynamic constructor resolves them through its own param mode, so the
     * two are not a byte-parity pair. The static handle's contract is that
     * its frames decode against the same dictionary. */
    size_t const frame_size = ZSTD_compress_usingCDict(c, out, cap, src, src_size, scd);
    CHECK(!ZSTD_isError(frame_size), "static cdict compression failed: %s",
          ZSTD_getErrorName(frame_size));
    CHECK(ZSTD_getDictID_fromCDict(scd) == 0, "raw-content dictID != 0");
    ZSTD_DDict *ddd = ZSTD_createDDict_advanced(dict, sizeof dict, ZSTD_dlm_byCopy,
                                                ZSTD_dct_rawContent, ZSTD_defaultCMem);
    ZSTD_DCtx *d = ZSTD_createDCtx();
    unsigned char *decoded = malloc(cap);
    size_t const round = ZSTD_decompress_usingDDict(d, decoded, cap, out, frame_size, ddd);
    CHECK(round == src_size && memcmp(decoded, src, src_size) == 0,
          "static cdict frame did not round-trip: %s", ZSTD_getErrorName(round));

    /* DDict: the estimator sizes the workspace exactly. Decode a frame built
     * with the plain dictionary entry, so both ddicts see the same stream. */
    size_t const ddict_size = ZSTD_estimateDDictSize(sizeof dict, ZSTD_dlm_byCopy);
    unsigned char *dws = aligned_alloc(8, (ddict_size + 7) & ~(size_t)7);
    CHECK(ZSTD_initStaticDDict(dws, ddict_size - 1, dict, sizeof dict, ZSTD_dlm_byCopy,
                               ZSTD_dct_rawContent) == NULL, "undersized ddict accepted");
    const ZSTD_DDict *sdd = ZSTD_initStaticDDict(dws, ddict_size, dict, sizeof dict,
                                                 ZSTD_dlm_byCopy, ZSTD_dct_rawContent);
    CHECK(sdd == (const ZSTD_DDict *)dws, "ddict init did not return the workspace address");
    unsigned char *frame = malloc(cap);
    size_t const plain = ZSTD_compress_usingDict(c, frame, cap, src, src_size,
                                                 dict, sizeof dict, 3);
    CHECK(!ZSTD_isError(plain), "dictionary compression failed: %s",
          ZSTD_getErrorName(plain));
    size_t const x = ZSTD_decompress_usingDDict(d, out, cap, frame, plain, sdd);
    size_t const y = ZSTD_decompress_usingDDict(d, decoded, cap, frame, plain, ddd);
    CHECK(x == src_size && y == src_size, "static/dynamic ddict decode failed");
    CHECK(memcmp(out, src, src_size) == 0 && memcmp(decoded, src, src_size) == 0,
          "static and dynamic ddict decode differ");
    printf("initStaticDDict: shape %zu bytes for a %zu-byte dictionary\n",
           ddict_size, sizeof dict);

    /* A static dictionary has no free entry: the reference's free would run
     * its allocator hook over caller memory, which the header excludes. */
    ZSTD_freeDDict(ddd);
    ZSTD_freeDCtx(d);
    ZSTD_freeCCtx(c);
    free(decoded);
    free(frame);
    free(dws);
    free(cws);
    free(out);
}

/* `ZSTD_CCtx_refThreadPool` is the family's only entry in the single-thread
 * archive: it stores the pointer without ever reading it, and the only value
 * a caller can produce is NULL. */
static void test_ref_thread_pool(unsigned char *src, size_t src_size) {
    int cookie = 0;
    ZSTD_CCtx *c = ZSTD_createCCtx();
    CHECK(ZSTD_CCtx_refThreadPool(c, NULL) == 0, "NULL pool refused");
    CHECK(ZSTD_CCtx_refThreadPool(c, (ZSTD_threadPool *)(void *)&cookie) == 0,
          "opaque non-NULL pool refused");

    /* The stage gate is the entry's only real check. */
    {
        ZSTD_inBuffer in = {src, src_size / 8, 0};
        unsigned char buf[64];
        ZSTD_outBuffer out = {buf, sizeof buf, 0};
        size_t const r = ZSTD_compressStream2(c, &out, &in, ZSTD_e_continue);
        CHECK(!ZSTD_isError(r), "stream open failed: %s", ZSTD_getErrorName(r));
        CHECK(error_code(ZSTD_CCtx_refThreadPool(c, NULL)) == ZSTD_error_stage_wrong,
              "mid-frame pool ref did not refuse");
        CHECK(error_code(ZSTD_CCtx_refThreadPool(c, (ZSTD_threadPool *)(void *)&cookie)) ==
                  ZSTD_error_stage_wrong, "mid-frame pool ref did not refuse");
    }
    CHECK(ZSTD_CCtx_reset(c, ZSTD_reset_session_only) == 0, "session reset failed");
    CHECK(ZSTD_CCtx_refThreadPool(c, NULL) == 0, "pool ref after a session reset refused");
    ZSTD_freeCCtx(c);
}

int main(void) {
    static unsigned char src[262144];
    make_text(src, sizeof src);

    test_static_cctx(src, sizeof src);
    test_static_dctx(src, sizeof src);
    test_static_dicts(src, sizeof src);
    test_ref_thread_pool(src, sizeof src);

    if (failures != 0) {
        printf("%d check(s) failed\n", failures);
        return 1;
    }
    printf("static-pool probe OK\n");
    return 0;
}
