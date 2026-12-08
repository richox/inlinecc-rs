/* Minimal math: extern declarations only, no SDK includes. */
#ifndef _INLINECC_MATH_H
#define _INLINECC_MATH_H

#define HUGE_VAL (1.0e999 * 1.0e999)
#define HUGE_VALF (1.0e999f * 1.0e999f)
#define HUGE_VALL (1.0e999L * 1.0e999L)
#define INFINITY HUGE_VAL
#define NAN (HUGE_VAL - HUGE_VAL)
#define M_E 2.7182818284590452354
#define M_PI 3.14159265358979323846
#define M_PI_2 1.57079632679489661923
#define M_PI_4 0.78539816339744830962
#define M_LN2 0.69314718055994530942
#define M_LN10 2.30258509299404568402

double sin(double x);
double cos(double x);
double tan(double x);
double asin(double x);
double acos(double x);
double atan(double x);
double atan2(double y, double x);
double sinh(double x);
double cosh(double x);
double tanh(double x);
double asinh(double x);
double acosh(double x);
double atanh(double x);

double exp(double x);
double exp2(double x);
double expm1(double x);
double log(double x);
double log2(double x);
double log10(double x);
double log1p(double x);
double frexp(double x, int *exp);
double ldexp(double x, int n);
double modf(double x, double *iptr);
double scalbn(double x, int n);
int ilogb(double x);
double logb(double x);

double pow(double x, double y);
double sqrt(double x);
double cbrt(double x);
double hypot(double x, double y);

double ceil(double x);
double floor(double x);
double round(double x);
double trunc(double x);
double rint(double x);
double nearbyint(double x);

double fabs(double x);
double fmod(double x, double y);
double remainder(double x, double y);
double remquo(double x, double y, int *quo);
double fma(double x, double y, double z);
double fmax(double x, double y);
double fmin(double x, double y);
double fdim(double x, double y);
double copysign(double x, double y);

double erf(double x);
double erfc(double x);
double tgamma(double x);
double lgamma(double x);

double nan(const char *tag);
double nextafter(double x, double y);
double nexttoward(double x, long double y);

float sinf(float x);
float cosf(float x);
float tanf(float x);
float asinf(float x);
float acosf(float x);
float atanf(float x);
float atan2f(float y, float x);
float sinhf(float x);
float coshf(float x);
float tanhf(float x);
float expf(float x);
float logf(float x);
float log10f(float x);
float log1pf(float x);
float expm1f(float x);
float powf(float x, float y);
float sqrtf(float x);
float cbrtf(float x);
float hypotf(float x, float y);
float fabsf(float x);
float ceilf(float x);
float floorf(float x);
float roundf(float x);
float truncf(float x);
float fmodf(float x, float y);
float fmaxf(float x, float y);
float fminf(float x, float y);
float copysignf(float x, float y);
float ldexpf(float x, int n);
float frexpf(float x, int *exp);
float modff(float x, float *iptr);

long double sinl(long double x);
long double cosl(long double x);
long double tanl(long double x);
long double asinl(long double x);
long double acosl(long double x);
long double atanl(long double x);
long double atan2l(long double y, long double x);
long double expl(long double x);
long double logl(long double x);
long double log10l(long double x);
long double powl(long double x, long double y);
long double sqrtl(long double x);
long double fabsl(long double x);
long double ceill(long double x);
long double floorl(long double x);
long double roundl(long double x);
long double truncl(long double x);
long double fmodl(long double x, long double y);
long double fmaxl(long double x, long double y);
long double fminl(long double x, long double y);
long double hypotl(long double x, long double y);
long double copysignl(long double x, long double y);
long double ldexpl(long double x, int n);
long double frexpl(long double x, int *exp);
long double modfl(long double x, long double *iptr);

#endif