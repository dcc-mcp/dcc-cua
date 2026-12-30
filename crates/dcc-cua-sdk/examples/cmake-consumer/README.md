# Out-of-tree CMake Consumer Template for `dcc-cua-sdk`

This example demonstrates linking a C11 consumer against a packaged `dcc-cua-sdk`
artifact via `find_package(dcc-cua-sdk 1.0 REQUIRED CONFIG)` and the imported
target `DccCua::sdk` without copying SDK source code or rebuilding Rust crates.

## Configure, Build, and Run

Assuming `<sdk-prefix>` contains:

- `include/dcc_cua_abi.h`
- `lib/dcc_cua_sdk.dll` (and optional `.dll.lib` / `.lib` / `.dll.a`), `libdcc_cua_sdk.so`, or `libdcc_cua_sdk.dylib`
- `cmake/dcc-cua-sdkConfig.cmake` and `cmake/dcc-cua-sdkConfigVersion.cmake`

```sh
cmake -S . -B build -DCMAKE_PREFIX_PATH="<sdk-prefix>"
cmake --build build
./build/dcc_cua_sdk_smoke
```

You can also point directly to flat build outputs with:

```sh
cmake -S . -B build \
  -Ddcc-cua-sdk_DIR="<path-to-cmake-dir>" \
  -DDCC_CUA_SDK_INCLUDE_DIR="<path-to-include-dir>" \
  -DDCC_CUA_SDK_LIBRARY_DIR="<path-to-binary-dir>"
```
