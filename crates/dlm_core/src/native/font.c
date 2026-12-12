/* Native faces own their bytes. The vector renderer reads them without
   registering them in the process-wide table used by ordinary DLM. */
void *dlm_font_open(uint8_t *bytes, size_t count) {
    if (!bytes || count < 12 || count > 134217728) return NULL;
    dvtf_font *face = malloc(sizeof *face + count);
    if (!face) return NULL;
    unsigned char *copy = (unsigned char *)(face + 1);
    memcpy(copy, bytes, count);
    if (dvtf_parse(copy, count, face)) {
        free(face);
        return NULL;
    }
    return face;
}

void dlm_font_close(void *face) {
    free(face);
}

/* Metrics are left/top relative to the line origin, width, height, and
   horizontal advance in 1/64 pixels. The coverage plane is tightly packed. */
int32_t dlm_font_mask(void *handle, uint32_t cp, uint32_t height,
                      int32_t *metrics, uint8_t *pixels, size_t capacity) {
    if (!metrics || !pixels || !height || height > 256 || cp > 0x10ffff ||
        (cp >= 0xd800 && cp <= 0xdfff)) return -1;
    const dvtf_font *face = handle;
    uint32_t glyph = face ? dvtf_glyph(face, cp) : 0;
    int64_t line = (int64_t)height * 16;
    int64_t em = line * 27 / 32;
    int64_t base = glyph ? em * face->asc / face->upem : 0;
    int64_t advance = glyph ? dvtf_advance(face, glyph) * em * 4 / face->upem : line * 3;
    if (advance < 0 || advance > INT32_MAX) return -2;
    memset(metrics, 0, 5 * sizeof *metrics);
    metrics[4] = (int32_t)advance;
    dvtf_piece piece = {glyph ? face : NULL, glyph, cp, 0, base};
    dvtf_text text = {&piece, 1, (nat_t)line, em, 1, 1, 0};
    dvy_scale scale = {1, 1};
    dvy_polys polys = {0};
    dvtf_text_polys(&text, &scale, &polys);
    dvy_ctx bounds = {0};
    dvy_bound_polys(&bounds, &polys);
    if (!bounds.has) {
        dvy_free_polys(&polys);
        return 0;
    }
    int64_t x = dvy_floor256(bounds.b[0]), y = dvy_floor256(bounds.b[1]);
    int64_t w = dvy_floor256(bounds.b[2] + 255) - x;
    int64_t h = dvy_floor256(bounds.b[3] + 255) - y;
    int64_t limit = 4 * (int64_t)height + 4;
    if (x < -limit || y < -limit || x > limit || y > limit ||
        w > limit || h > limit || (size_t)(w * h) > capacity) {
        dvy_free_polys(&polys);
        return -2;
    }
    for (size_t i = 0; i < polys.n; i++) {
        for (size_t j = 0; j < polys.v[i].n; j++) {
            polys.v[i].p[j].x -= x * 256;
            polys.v[i].p[j].y -= y * 256;
        }
    }
    size_t count = (size_t)(w * h);
    nat_t *image = calloc(count + 2, sizeof *image);
    if (!image) {
        dvy_free_polys(&polys);
        return -3;
    }
    dvy_paint white = {0, {0}, 0xffffffffu, 0};
    dvy_shape(image, (size_t)w, &polys, 0, &white, (dvy_clip){0, 0, w, h});
    for (size_t i = 0; i < count; i++) pixels[i] = (uint8_t)(image[i + 2] & 255);
    free(image);
    dvy_free_polys(&polys);
    metrics[0] = (int32_t)x;
    metrics[1] = (int32_t)y;
    metrics[2] = (int32_t)w;
    metrics[3] = (int32_t)h;
    return 0;
}
