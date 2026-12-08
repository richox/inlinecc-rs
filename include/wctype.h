/* Minimal wctype: extern declarations only. */
#ifndef _INLINECC_WCTYPE_H
#define _INLINECC_WCTYPE_H

typedef unsigned int wint_t;
typedef unsigned int wctype_t;

#define WEOF ((wint_t)0xffffffffu)

int iswalnum(wint_t c);
int iswalpha(wint_t c);
int iswblank(wint_t c);
int iswcntrl(wint_t c);
int iswdigit(wint_t c);
int iswgraph(wint_t c);
int iswlower(wint_t c);
int iswprint(wint_t c);
int iswpunct(wint_t c);
int iswspace(wint_t c);
int iswupper(wint_t c);
int iswxdigit(wint_t c);
wint_t towlower(wint_t c);
wint_t towupper(wint_t c);

#endif