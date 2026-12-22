/* Copyright (c) 2026 Syluxium Industries */
/* SPDX-License-Identifier: MPL-2.0 */

#include <features.h>
#include <limits.h>
#include <malloc.h>
#include <stddef.h>

#if defined(__linux__) && defined(__x86_64__) && defined(__GLIBC__)
__asm__(".symver mimir_asinf_base,asinf@GLIBC_2.2.5");
__asm__(".symver mimir_acosf_base,acosf@GLIBC_2.2.5");
__asm__(".symver mimir_atan2f_base,atan2f@GLIBC_2.2.5");

float mimir_asinf_base(float);
float mimir_acosf_base(float);
float mimir_atan2f_base(float, float);

float __wrap_asinf(float x) { return mimir_asinf_base(x); }
float __wrap_acosf(float x) { return mimir_acosf_base(x); }
float __wrap_atan2f(float y, float x) { return mimir_atan2f_base(y, x); }

__asm__(".symver mimir_coshf_base,coshf@GLIBC_2.2.5");
__asm__(".symver mimir_sinhf_base,sinhf@GLIBC_2.2.5");
__asm__(".symver mimir_acoshf_base,acoshf@GLIBC_2.2.5");
__asm__(".symver mimir_atanhf_base,atanhf@GLIBC_2.2.5");

float mimir_coshf_base(float);
float mimir_sinhf_base(float);
float mimir_acoshf_base(float);
float mimir_atanhf_base(float);

float __wrap_coshf(float x) { return mimir_coshf_base(x); }
float __wrap_sinhf(float x) { return mimir_sinhf_base(x); }
float __wrap_acoshf(float x) { return mimir_acoshf_base(x); }
float __wrap_atanhf(float x) { return mimir_atanhf_base(x); }
#endif

#if defined(__linux__) && defined(__GLIBC__)
static int mimir_clamp(size_t value, size_t limit) {
    return value > limit ? (int)limit : (int)value;
}

__attribute__((visibility("default"))) struct mallinfo mallinfo(void) {
    struct mallinfo2 full = mallinfo2();
    struct mallinfo out;
    size_t half = INT_MAX / 2;
    out.arena = mimir_clamp(full.arena, half);
    out.ordblks = mimir_clamp(full.ordblks, INT_MAX);
    out.smblks = mimir_clamp(full.smblks, INT_MAX);
    out.hblks = mimir_clamp(full.hblks, INT_MAX);
    out.hblkhd = mimir_clamp(full.hblkhd, half);
    out.usmblks = mimir_clamp(full.usmblks, INT_MAX);
    out.fsmblks = mimir_clamp(full.fsmblks, INT_MAX);
    out.uordblks = mimir_clamp(full.uordblks, INT_MAX);
    out.fordblks = mimir_clamp(full.fordblks, INT_MAX);
    out.keepcost = mimir_clamp(full.keepcost, INT_MAX);
    return out;
}
#endif
