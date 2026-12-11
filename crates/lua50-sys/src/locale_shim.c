/* Number conversions of Lua in the "C" locale (see locale_shim.h). */
#include <locale.h>
#include <math.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "lua.h"

/* Room Lua gives lua_number2str (a char[32]); "%.14g" needs at most 22. */
#define GZ_NUMBER_SIZE 32

/* Writes "nan" for any NaN, whatever its sign or payload, as the Mac C library's "%.14g" does, and returns 1;
 * returns 0 for any other number. The host's C library is not asked: the Microsoft runtime writes the negative NaN
 * (what 0/0 gives on x86) as "-nan(ind)" and glibc as "-nan". */
static int gz_nan_text(char *s, double n) {
  if (!isnan(n))
    return 0;
  memcpy(s, "nan", sizeof "nan");
  return 1;
}

#ifdef _WIN32

#define WIN32_LEAN_AND_MEAN
#include <windows.h>

static _locale_t gz_c_locale(void) {
  static void *volatile cached;
  void *loc = InterlockedCompareExchangePointer(&cached, NULL, NULL);
  if (loc == NULL) {
    _locale_t made = _create_locale(LC_ALL, "C");
    loc = InterlockedCompareExchangePointer(&cached, made, NULL);
    if (loc == NULL)
      return made;
    _free_locale(made);
  }
  return (_locale_t)loc;
}

double av_lua_str2number(const char *s, char **end) {
  return _strtod_l(s, end, gz_c_locale());
}

void av_lua_number2str(char *s, double n) {
  if (gz_nan_text(s, n))
    return;
  _snprintf_s_l(s, GZ_NUMBER_SIZE, _TRUNCATE, LUA_NUMBER_FMT, gz_c_locale(), n);
}

#else

#include <pthread.h>
#ifdef __APPLE__
#include <xlocale.h>
#endif

static locale_t gz_c;
static pthread_once_t gz_c_once = PTHREAD_ONCE_INIT;

static void gz_make_c_locale(void) {
  gz_c = newlocale(LC_ALL_MASK, "C", (locale_t)0);
}

/* uselocale changes the calling thread only. */
static locale_t gz_enter_c_locale(void) {
  pthread_once(&gz_c_once, gz_make_c_locale);
  return uselocale(gz_c);
}

double av_lua_str2number(const char *s, char **end) {
  locale_t old = gz_enter_c_locale();
  double r = strtod(s, end);
  uselocale(old);
  return r;
}

void av_lua_number2str(char *s, double n) {
  if (gz_nan_text(s, n))
    return;
  locale_t old = gz_enter_c_locale();
  snprintf(s, GZ_NUMBER_SIZE, LUA_NUMBER_FMT, n);
  uselocale(old);
}

#endif
