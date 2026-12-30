# SPDX-License-Identifier: MIT
# CMake package configuration for dcc-cua-sdk (DccCua::sdk).
#
# Expected layout under PACKAGE_PREFIX_DIR:
#   include/dcc_cua_abi.h
#   lib/ (or bin/ on Windows) containing dcc_cua_sdk.dll / libdcc_cua_sdk.so / libdcc_cua_sdk.dylib
# Optional override variables:
#   DCC_CUA_SDK_INCLUDE_DIR  - directory containing dcc_cua_abi.h
#   DCC_CUA_SDK_LIBRARY_DIR  - directory containing the shared library / import library
#   DCC_CUA_SDK_RUNTIME_DIR  - directory containing the runtime DLL (Windows)

include_guard(GLOBAL)

get_filename_component(_dcc_cua_sdk_cmake_dir "${CMAKE_CURRENT_LIST_FILE}" DIRECTORY)
get_filename_component(_dcc_cua_sdk_default_prefix "${_dcc_cua_sdk_cmake_dir}/.." ABSOLUTE)

if(DEFINED DCC_CUA_SDK_INCLUDE_DIR)
  set(_dcc_cua_include_dir "${DCC_CUA_SDK_INCLUDE_DIR}")
elseif(EXISTS "${_dcc_cua_sdk_default_prefix}/include/dcc_cua_abi.h")
  set(_dcc_cua_include_dir "${_dcc_cua_sdk_default_prefix}/include")
elseif(EXISTS "${_dcc_cua_sdk_default_prefix}/dcc_cua_abi.h")
  set(_dcc_cua_include_dir "${_dcc_cua_sdk_default_prefix}")
endif()

set(_dcc_cua_search_dirs)
if(DEFINED DCC_CUA_SDK_LIBRARY_DIR)
  list(APPEND _dcc_cua_search_dirs "${DCC_CUA_SDK_LIBRARY_DIR}")
endif()
if(DEFINED DCC_CUA_SDK_RUNTIME_DIR)
  list(APPEND _dcc_cua_search_dirs "${DCC_CUA_SDK_RUNTIME_DIR}")
endif()
list(APPEND _dcc_cua_search_dirs
  "${_dcc_cua_sdk_default_prefix}/lib"
  "${_dcc_cua_sdk_default_prefix}/bin"
  "${_dcc_cua_sdk_default_prefix}"
)

if(WIN32)
  find_file(_dcc_cua_runtime_dll
    NAMES dcc_cua_sdk.dll
    PATHS ${_dcc_cua_search_dirs}
    NO_DEFAULT_PATH
  )
  find_file(_dcc_cua_implib
    NAMES dcc_cua_sdk.dll.lib dcc_cua_sdk.lib libdcc_cua_sdk.dll.a
    PATHS ${_dcc_cua_search_dirs}
    NO_DEFAULT_PATH
  )
  if(NOT _dcc_cua_include_dir OR NOT _dcc_cua_runtime_dll)
    set(dcc-cua-sdk_FOUND FALSE)
    set(dcc-cua-sdk_NOT_FOUND_MESSAGE "Could not locate dcc_cua_abi.h and dcc_cua_sdk.dll under ${_dcc_cua_sdk_default_prefix}")
    return()
  endif()
  if(NOT TARGET DccCua::sdk)
    add_library(DccCua::sdk SHARED IMPORTED)
    set_target_properties(DccCua::sdk PROPERTIES
      IMPORTED_LOCATION "${_dcc_cua_runtime_dll}"
      INTERFACE_INCLUDE_DIRECTORIES "${_dcc_cua_include_dir}"
    )
    if(_dcc_cua_implib)
      set_target_properties(DccCua::sdk PROPERTIES
        IMPORTED_IMPLIB "${_dcc_cua_implib}"
      )
    endif()
  endif()
elseif(APPLE)
  find_file(_dcc_cua_shared_lib
    NAMES libdcc_cua_sdk.dylib
    PATHS ${_dcc_cua_search_dirs}
    NO_DEFAULT_PATH
  )
  if(NOT _dcc_cua_include_dir OR NOT _dcc_cua_shared_lib)
    set(dcc-cua-sdk_FOUND FALSE)
    set(dcc-cua-sdk_NOT_FOUND_MESSAGE "Could not locate dcc_cua_abi.h and libdcc_cua_sdk.dylib under ${_dcc_cua_sdk_default_prefix}")
    return()
  endif()
  if(NOT TARGET DccCua::sdk)
    add_library(DccCua::sdk SHARED IMPORTED)
    set_target_properties(DccCua::sdk PROPERTIES
      IMPORTED_LOCATION "${_dcc_cua_shared_lib}"
      INTERFACE_INCLUDE_DIRECTORIES "${_dcc_cua_include_dir}"
    )
  endif()
else()
  find_file(_dcc_cua_shared_lib
    NAMES libdcc_cua_sdk.so
    PATHS ${_dcc_cua_search_dirs}
    NO_DEFAULT_PATH
  )
  if(NOT _dcc_cua_include_dir OR NOT _dcc_cua_shared_lib)
    set(dcc-cua-sdk_FOUND FALSE)
    set(dcc-cua-sdk_NOT_FOUND_MESSAGE "Could not locate dcc_cua_abi.h and libdcc_cua_sdk.so under ${_dcc_cua_sdk_default_prefix}")
    return()
  endif()
  if(NOT TARGET DccCua::sdk)
    add_library(DccCua::sdk SHARED IMPORTED)
    set_target_properties(DccCua::sdk PROPERTIES
      IMPORTED_LOCATION "${_dcc_cua_shared_lib}"
      INTERFACE_INCLUDE_DIRECTORIES "${_dcc_cua_include_dir}"
    )
  endif()
endif()

set(dcc-cua-sdk_FOUND TRUE)
set(dcc-cua-sdk_INCLUDE_DIRS "${_dcc_cua_include_dir}")
set(dcc-cua-sdk_TARGET_ARCH "${CMAKE_SYSTEM_PROCESSOR}")
