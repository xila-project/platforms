/**
 * @file lv_conf.h
 * Configuration of LVGL 9.6 for Xila.
 *
 * This file holds only the options whose value differs from the built-in
 * default of LVGL (`lv_conf_internal.h`). For any other option, copy its
 * definition from `lv_conf_template.h` of LVGL. An update of LVGL can change a
 * default: compare the resolved options of the two versions.
 */

/* clang-format off */
#ifndef LV_CONF_H
#define LV_CONF_H

/*============================================================================
 * MEMORY AND STANDARD LIBRARY
 *============================================================================*/

#define LV_USE_STDLIB_MALLOC LV_STDLIB_CUSTOM

/* Core gives LVGL its allocator, its string functions and its formatter, so
 * LVGL does not add its own copies. */
#define LV_USE_STDLIB_STRING LV_STDLIB_CUSTOM
#define LV_USE_STDLIB_SPRINTF LV_STDLIB_CUSTOM

/* A bare-metal target can have no `<inttypes.h>`. */
#define LV_INTTYPES_INCLUDE <xila_inttypes.h>

/*============================================================================
 * RENDERING
 *============================================================================*/

/** The pixel formats that the software renderer does not draw (record 0371).
 *  Each format that is on adds its blend code to the firmware. A draw that
 *  needs a format that is off draws nothing, without a build error. The
 *  `software_draw_<format>` Cargo features of `xila-graphics` set a format to
 *  1. A replacement `lv_conf.h` must keep the `#ifndef` guards, so that these
 *  features work.
 */

/** RGB565A8: `software_draw_rgb565a8` */
#ifndef LV_DRAW_SW_SUPPORT_RGB565A8
#define LV_DRAW_SW_SUPPORT_RGB565A8 0
#endif
/** RGB888: `software_draw_rgb888`. Horizontal gradients need it. */
#ifndef LV_DRAW_SW_SUPPORT_RGB888
#define LV_DRAW_SW_SUPPORT_RGB888 0
#endif
/** XRGB8888: `software_draw_xrgb8888`, part of `rendering_xrgb8888` */
#ifndef LV_DRAW_SW_SUPPORT_XRGB8888
#define LV_DRAW_SW_SUPPORT_XRGB8888 0
#endif
/** ARGB8888 premultiplied: `software_draw_argb8888_premultiplied` */
#ifndef LV_DRAW_SW_SUPPORT_ARGB8888_PREMULTIPLIED
#define LV_DRAW_SW_SUPPORT_ARGB8888_PREMULTIPLIED 0
#endif
/** L8: `software_draw_l8` */
#ifndef LV_DRAW_SW_SUPPORT_L8
#define LV_DRAW_SW_SUPPORT_L8 0
#endif
/** AL88: `software_draw_al88` */
#ifndef LV_DRAW_SW_SUPPORT_AL88
#define LV_DRAW_SW_SUPPORT_AL88 0
#endif
/** I1: `software_draw_i1` */
#ifndef LV_DRAW_SW_SUPPORT_I1
#define LV_DRAW_SW_SUPPORT_I1 0
#endif

/*============================================================================
 * OBJECTS AND PUBLIC INTERFACE
 *============================================================================*/

/* The tests render an object into a buffer with `lv_snapshot_take()`. */
#define LV_USE_SNAPSHOT 1
#define LV_USE_PRIVATE_API 1
/* The style cache adds 8 bytes to each object. */
#define LV_OBJ_STYLE_CACHE 0
/* The object handles of `lvgl-rust` keep their slot in the identifier of the
 * object and define the identifier functions (record 0042). */
#define LV_USE_OBJ_ID 1
#define LV_USE_OBJ_ID_BUILTIN 0

/*============================================================================
 * FONTS
 *============================================================================*/

/* Xila generates its fonts with the glyph set of the build. The default font is
 * the generated medium font, so LVGL does not link its built-in font
 * (Core #1100). */
#define LV_FONT_MONTSERRAT_14 0
#define LV_USE_CUSTOM_FONT_DEFAULT 1
#define LV_FONT_CUSTOM_DECLARE LV_FONT_DECLARE(xila_font_medium)
#define LV_FONT_DEFAULT &xila_font_medium

/*============================================================================
 * WIDGETS AND THEMES
 *============================================================================*/

/* Xila does not use these parts, so LVGL does not build them. */
#define LV_USE_ANIMIMG 0
#define LV_USE_ARCLABEL 0
#define LV_USE_IMAGEBUTTON 0
#define LV_USE_MENU 0
#define LV_USE_SCALE 0
#define LV_USE_SPAN 0
#define LV_USE_TABLE 0
#define LV_USE_WIN 0
#define LV_USE_OBSERVER 0
/* Xila uses the shadcn theme of `lvgl-rust-sys`. */
#define LV_USE_THEME_DEFAULT 0
#define LV_USE_THEME_SIMPLE 0
#define LV_USE_THEME_MONO 0
/* LVGL tests whether these two names are defined, so they stay although their
 * text is the default. */
#define LV_MONDAY_STR "Mo"
#define LV_JANUARY_STR "January"

/*============================================================================
 * ASSERTIONS
 *============================================================================*/

/* LVGL checks an allocation with this assertion before any of its own NULL
 * checks, and most of its call sites use the block without a check. The
 * graphics executor of Core refuses a call before LVGL runs out of memory. */
#define LV_USE_ASSERT_MALLOC 1
#define LV_USE_ASSERT_NULL 1

/** Report a failed LVGL assertion through the Core panic handler. */
#ifndef __ASSEMBLER__
#ifdef __cplusplus
extern "C" {
#endif
void xila_lvgl_assertion_failed(void) __attribute__((noreturn));
#ifdef __cplusplus
}
#endif
#endif
#define LV_ASSERT_HANDLER xila_lvgl_assertion_failed();

/*============================================================================
 * BUILD
 *============================================================================*/

/* Xila does not build the examples of LVGL. */
#define LV_BUILD_EXAMPLES 0

#endif /*LV_CONF_H*/
