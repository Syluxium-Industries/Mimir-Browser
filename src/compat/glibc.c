/* Copyright (c) 2026 Syluxium Industries */
/* SPDX-License-Identifier: MPL-2.0 */

#include <features.h>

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
#endif
