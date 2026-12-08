/* Minimal uchar (C11): Unicode character types. */
#ifndef _INLINECC_UCHAR_H
#define _INLINECC_UCHAR_H

#include <stddef.h>

typedef unsigned short char16_t;
typedef unsigned int char32_t;

unsigned long mbrtoc16(char16_t *out, const char *in, unsigned long n,
                       void *st);
unsigned long c16rtomb(char *out, char16_t in, void *st);
unsigned long mbrtoc32(char32_t *out, const char *in, unsigned long n,
                       void *st);
unsigned long c32rtomb(char *out, char32_t in, void *st);

#endif