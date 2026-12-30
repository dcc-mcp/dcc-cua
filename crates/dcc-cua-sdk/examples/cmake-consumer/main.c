/* SPDX-License-Identifier: MIT */
#include <stdio.h>
#include <string.h>

#include "dcc_cua_abi.h"

int main(void) {
  DccCuaAbiVersion version = {0};
  DccCuaStatus status = dcc_cua_abi_version_v1(&version);
  if (status != DCC_CUA_STATUS_OK) {
    fprintf(stderr, "dcc_cua_abi_version_v1 failed: %d\n", (int)status);
    return 1;
  }
  if (!dcc_cua_abi_is_compatible_v1(1, 0) ||
      !dcc_cua_abi_is_compatible_v1(1, 1) ||
      dcc_cua_abi_is_compatible_v1(2, 0)) {
    fprintf(stderr, "unexpected ABI compatibility check result\n");
    return 2;
  }

  DccCuaHandle *handle = NULL;
  DccCuaBuffer error = {0};
  status = dcc_cua_create_v1(NULL, 0, &handle, &error);
  if (status != DCC_CUA_STATUS_OK || handle == NULL) {
    fprintf(stderr, "dcc_cua_create_v1 failed: %d\n", (int)status);
    dcc_cua_buffer_free_v1(&error);
    return 3;
  }

  DccCuaBuffer manifest = {0};
  status = dcc_cua_feature_manifest_json_v1(handle, &manifest, &error);
  if (status != DCC_CUA_STATUS_OK || manifest.data == NULL || manifest.len == 0) {
    fprintf(stderr, "dcc_cua_feature_manifest_json_v1 failed: %d\n", (int)status);
    dcc_cua_buffer_free_v1(&manifest);
    dcc_cua_buffer_free_v1(&error);
    dcc_cua_destroy_v1(&handle);
    return 4;
  }

  printf("ABI %u.%u.%u OK | manifest (%zu bytes): %.*s\n",
         (unsigned)version.major,
         (unsigned)version.minor,
         (unsigned)version.patch,
         manifest.len,
         (int)manifest.len,
         (const char *)manifest.data);

  dcc_cua_buffer_free_v1(&manifest);
  dcc_cua_buffer_free_v1(&error);
  dcc_cua_destroy_v1(&handle);
  return 0;
}
