cmake_minimum_required(VERSION 3.18)
project(dcc_cua_sdk_consumer LANGUAGES C)

set(CMAKE_C_STANDARD 11)
set(CMAKE_C_STANDARD_REQUIRED ON)

find_package(dcc-cua-sdk 1.0 REQUIRED CONFIG)

add_executable(dcc_cua_sdk_smoke main.c)
target_link_libraries(dcc_cua_sdk_smoke PRIVATE DccCua::sdk)

if(WIN32)
  add_custom_command(TARGET dcc_cua_sdk_smoke POST_BUILD
    COMMAND ${CMAKE_COMMAND} -E copy_if_different
      "$<TARGET_FILE:DccCua::sdk>"
      "$<TARGET_FILE_DIR:dcc_cua_sdk_smoke>"
    COMMENT "Copying dcc_cua_sdk.dll beside smoke executable"
  )
endif()
