/* Included by lua.h through LUA_USER_H. Makes Lua read and write numbers with a '.' decimal point whatever the
 * process C locale is. */
#ifndef gz_locale_shim_h
#define gz_locale_shim_h

double av_lua_str2number(const char *s, char **end);
void av_lua_number2str(char *s, double n);

#define lua_str2number av_lua_str2number
#define lua_number2str av_lua_number2str

#endif
