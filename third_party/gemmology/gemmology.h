// The fast code of `fxtranslate` for Microsoft's compiler, which has no `std::aligned_alloc`.
// The library takes this file instead of its own `gemmology.h` (`GEMMOLOGY_DIR` in
// `.cargo/config.toml`), and gets its own one from here.
#pragma once

#ifdef _MSC_VER
#include <cstdlib>
#include <malloc.h>
#include <memory>
#include <string>
#include <vector>
#endif

// By way of the folder of `xsimd`, the only other one the library looks in.
#include <../../gemmology/gemmology.h>

#ifdef _MSC_VER
namespace std {
inline void *rwmm_aligned_alloc(size_t alignment, size_t size) { return _aligned_malloc(size, alignment); }
inline void rwmm_aligned_free(void *memory) { _aligned_free(memory); }
}
// All that the library frees itself comes from its `aligned`.
#define aligned_alloc rwmm_aligned_alloc
#define free rwmm_aligned_free
#endif
