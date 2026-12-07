#ifndef OPENIOS_SIM_HOST_H
#define OPENIOS_SIM_HOST_H
/* C ABI of openios_sim_host.dll (crates/openios-sim-host). */
#include <stddef.h>
#include <stdint.h>

typedef struct OiHost OiHost;

typedef struct OiDevice {
  float width_pt, height_pt, scale, safe_top, safe_bottom;
} OiDevice;

/* kind: 1 = pointer down, 2 = pointer up, 3 = pointer move, 4 = wheel notches (x, y are the
 * distance in points), 5 = touchpad scroll (same, 1:1), 9 = close requested,
 * 22 = the window took the press back (it became a scroll).
 * Only when this app was started by `openios live` (oi_host_piped): 20 = write the
 * state snapshot and exit, 21 = typed text is waiting (oi_host_take_text).
 * Runs on the window thread (or the pipe reader thread). */
typedef void (*OiEventFn)(uint32_t kind, float x, float y, void *ctx);

int32_t oi_device_default(OiDevice *out);
OiHost *oi_host_create(float scale);
int32_t oi_host_start_window(OiHost *host, float width_pt, float height_pt,
                             const uint8_t *title, size_t title_len,
                             OiEventFn callback, void *ctx);
int32_t oi_text_measure(OiHost *host, const uint8_t *text, size_t len,
                        float size, uint32_t weight, float max_w,
                        float *out_w, float *out_h);
int32_t oi_host_submit(OiHost *host, const uint8_t *bytes, size_t len);
int32_t oi_host_screenshot(OiHost *host, const uint8_t *path, size_t len);
void oi_host_stats(OiHost *host, uint64_t *raster_us, uint64_t *present_us);
void oi_host_stop(OiHost *host);

/* Scene protocol (crates/openios-sim-host/src/scene_abi.rs). Return codes: 0 ok,
 * -1 bad argument, -2 poisoned lock, -3 bad bytes or nothing to render (scroll
 * calls: not a scroll view of the last render), -4 scene rejected / layout
 * failed, -5 scrolling disabled, -9 internal panic. Functions that copy
 * text return its full length and copy at most `cap` bytes. */
int32_t oi_scene_commit(OiHost *host, const uint8_t *bytes, size_t len);
size_t oi_scene_last_error(OiHost *host, uint8_t *buf, size_t cap);
int32_t oi_scene_render(OiHost *host);
size_t oi_scene_diag_count(OiHost *host);
size_t oi_scene_diag(OiHost *host, size_t index, uint8_t *buf, size_t cap);
/* Id of the innermost button containing the point (device points), 0 if none. */
uint64_t oi_scene_hit_test(OiHost *host, float x, float y);
/* Frame x, y, w, h of a placed scene node (out: four floats); -3 if not placed. */
int32_t oi_scene_frame(OiHost *host, uint64_t id, float *out);
size_t oi_scene_dump(OiHost *host, uint8_t *buf, size_t cap);
/* Scrolling. The scroll offsets are state of a compositor, not of the scene or the
 * layout. oi_scene_input kind 1 (OI_INPUT_WHEEL) is a wheel or touchpad scroll at
 * the point (x, y): (dx, dy) is how far the content moves in points, positive dy
 * shows later content. The innermost scroll region under the point that can move
 * takes it, one at its limit passes it on to the one around it, disabled regions
 * do not move. It returns the node id of the region that moved, or 0 (nothing needs
 * rendering then). oi_scene_scroll_to sets the offset of a region (clamped; 0, or -3
 * if id is not a scroll region of the last render). oi_scene_scroll_offset writes
 * x, y (out: two floats); -3 if not a scroll region. The new offset shows after
 * the next oi_scene_render, which does not lay out again. oi_scene_frame, hit tests
 * and the dump report screen-space frames with the offsets applied. */
#define OI_INPUT_WHEEL 1
uint64_t oi_scene_input(OiHost *host, uint32_t kind, float x, float y, float dx, float dy);
int32_t oi_scene_scroll_to(OiHost *host, uint64_t id, float x, float y);
int32_t oi_scene_scroll_offset(OiHost *host, uint64_t id, float *out);
/* Scroll motion (inertia, rubber band, eased wheel). The host has no clock: every call
 * names a time t_us in microseconds on the caller's clock, and the motion is a closed-form
 * function of it (same result for any number of oi_scene_advance calls). Render afterwards.
 * oi_scene_pointer: phase 1 down, 2 up, 3 move, 4 cancel; returns 0 = the app gets the
 * event, 1 = this event made the gesture a scroll (cancel the press in the app, do not
 * pass the event), 2 = consumed, negative on error. oi_scene_wheel: like OI_INPUT_WHEEL,
 * eased over 120 ms when pixels is 0 (notches), applied at once when 1 (touchpad).
 * oi_scene_advance: 1 while something still moves, else 0. */
int32_t oi_scene_pointer(OiHost *host, uint32_t phase, float x, float y, uint64_t t_us);
uint64_t oi_scene_wheel(OiHost *host, float x, float y, float dx, float dy, uint32_t pixels, uint64_t t_us);
int32_t oi_scene_advance(OiHost *host, uint64_t t_us);

/* GeometryReader and custom Layout (crates/openios-sim-host/src/layout_abi.rs).
 * A GeometryReader's content depends on its size: after oi_scene_render, call
 * oi_scene_geometry_next until it returns 0. Each call takes one reader whose
 * proxy changed and writes eight floats to out: width, height, x, y (screen
 * space), safe area top, leading, bottom, trailing. Rebuild that reader's
 * content from them, commit and render again; the engine stops reporting after
 * 8 rounds and puts a diagnostic in the list.
 * A custom Layout runs inside oi_scene_render: the engine calls the registered
 * functions with the scene node id. flags: bit 0 = width unspecified (nil), bit 1
 * = height unspecified. Return 0 on success, non-zero if the node has no layout.
 * measure writes width, height to out. place gets the bounds (absolute points)
 * and the proposal the layout was given. Inside a callback the front-end may call
 * only oi_layout_child_count, oi_layout_measure and oi_layout_place (no host
 * handle, no lock): any other oi_* call would wait for the lock the pass holds.
 * oi_layout_measure: size of subview index for a proposal -> out (two floats);
 * oi_layout_place: puts the unit point (ax, ay) of subview index at (x, y)
 * (absolute points), measured with the proposal. 0 ok, -1 bad index, -3 not
 * inside a callback. A null measure or place removes the callbacks. */
typedef int32_t (*OiLayoutMeasureFn)(void *ctx, uint64_t node, uint32_t flags,
                                     float w, float h, float *out);
typedef int32_t (*OiLayoutPlaceFn)(void *ctx, uint64_t node, float x, float y,
                                   float w, float h, uint32_t flags, float pw, float ph);
int32_t oi_scene_set_layout_callbacks(OiHost *host, OiLayoutMeasureFn measure,
                                      OiLayoutPlaceFn place, void *ctx);
uint64_t oi_scene_geometry_next(OiHost *host, float *out);
size_t oi_layout_child_count(void);
int32_t oi_layout_measure(size_t index, uint32_t flags, float w, float h, float *out);
int32_t oi_layout_place(size_t index, float x, float y, float ax, float ay,
                        uint32_t flags, float w, float h);
/* Under `openios live` (OPENIOS_SIM_PIPE set): frames go to that process as display
 * lists and input comes back through the event callback. The window belongs to it. */
int32_t oi_host_piped(OiHost *host);
/* One more input event was fully handled (and its frame sent). -5 when not piped. */
int32_t oi_host_ack_input(OiHost *host);
/* phase 0: values restored at launch; phase 1: values saved before exit. */
int32_t oi_host_report_state(OiHost *host, uint32_t phase, uint32_t kept, uint32_t lost, uint32_t skipped);
/* One runtime note line to the window process. */
int32_t oi_host_note(OiHost *host, const uint8_t *text, size_t len);
/* Oldest typed text: returns its full length, copies it (and removes it) only if it fits. */
size_t oi_host_take_text(OiHost *host, uint8_t *buf, size_t cap);

#endif
