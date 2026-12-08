/* Minimal wchar: extern declarations only. `wchar_t` is 32-bit on both
   supported platforms (Darwin and Linux). */
#ifndef _INLINECC_WCHAR_H
#define _INLINECC_WCHAR_H

#include <stddef.h>
#include <wctype.h>

typedef int wchar_t;
typedef struct {
  long __opaque;
} mbstate_t;

#define WCHAR_MAX 2147483647
#define WCHAR_MIN (-2147483647 - 1)

wchar_t *wcscpy(wchar_t *dst, const wchar_t *src);
wchar_t *wcsncpy(wchar_t *dst, const wchar_t *src, unsigned long n);
wchar_t *wcscat(wchar_t *dst, const wchar_t *src);
wchar_t *wcsncat(wchar_t *dst, const wchar_t *src, unsigned long n);
int wcscmp(const wchar_t *a, const wchar_t *b);
int wcsncmp(const wchar_t *a, const wchar_t *b, unsigned long n);
wchar_t *wcschr(const wchar_t *s, wchar_t c);
wchar_t *wcsrchr(const wchar_t *s, wchar_t c);
unsigned long wcslen(const wchar_t *s);
wchar_t *wcsstr(const wchar_t *hay, const wchar_t *needle);
double wcstod(const wchar_t *s, wchar_t **end);
long wcstol(const wchar_t *s, wchar_t **end, int base);
unsigned long wcstoul(const wchar_t *s, wchar_t **end, int base);

wint_t fgetwc(void *stream);
wint_t fputwc(wchar_t c, void *stream);
wint_t getwc(void *stream);
wint_t putwc(wchar_t c, void *stream);
wint_t ungetwc(wint_t c, void *stream);
int fwide(void *stream, int mode);

int wprintf(const wchar_t *fmt, ...);
int fwprintf(void *stream, const wchar_t *fmt, ...);
int swprintf(wchar_t *buf, unsigned long n, const wchar_t *fmt, ...);

unsigned long mbsrtowcs(wchar_t *dst, const char **src, unsigned long n,
                        mbstate_t *st);
unsigned long wcsrtombs(char *dst, const wchar_t **src, unsigned long n,
                        mbstate_t *st);
unsigned long mbrtowc(wchar_t *out, const char *in, unsigned long n,
                      mbstate_t *st);
unsigned long wcrtomb(char *out, wchar_t in, mbstate_t *st);

#endif