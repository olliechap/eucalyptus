/* `__FILE__` is kept in the binary, as `SDL_assert_release` and libopus's `celt_assert` keep it. */
const char *where_am_i(void) { return __FILE__; }
