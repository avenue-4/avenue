/* Accessors for lua_State fields the SimCity 4 glue reads directly
 * (nCcalls at +0x5a and G(L)->mainthread at l_G+0x78 in the x86-64 binary).
 * Kept in C so the layout always matches the compiled Lua. */
#include "lstate.h"

unsigned short av_lua_nccalls(lua_State *L) { return L->nCcalls; }
lua_State *av_lua_mainthread(lua_State *L) { return G(L)->mainthread; }
size_t av_lua_extraspace(void) { return sizeof(union UEXTRASPACE_PROBE { L_Umaxalign a; LUA_USERSTATE b; }); }
