#ifndef OPENIOS_SIM_HOST_H
#define OPENIOS_SIM_HOST_H
/* C ABI of openios_sim_host.dll (crates/openios-sim-host). */
#include <stddef.h>
#include <stdint.h>

typedef struct OiHost OiHost;

typedef struct OiDevice {
  float width_pt, height_pt, scale, safe_top, safe_bottom;
} OiDevice;

/* kind: 1 = pointer down, 2 = pointer up, 9 = close requested. Runs on the window thread. */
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

#endif
