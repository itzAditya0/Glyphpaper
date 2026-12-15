// The renderer's C API (src/saver.rs), for GlyphpaperView.swift.
#include <stdint.h>

typedef struct Saver Saver;

Saver *glyphpaper_saver_new(void *metal_layer, uint32_t width, uint32_t height, float scale,
                            uint32_t display, const char *data_dir);
void glyphpaper_saver_resize(Saver *saver, uint32_t width, uint32_t height, float scale);
double glyphpaper_saver_draw(Saver *saver);
_Bool glyphpaper_saver_check(Saver *saver);
void glyphpaper_saver_free(Saver *saver);
const char *glyphpaper_saver_error(void);
