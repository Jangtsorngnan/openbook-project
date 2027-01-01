cmake_minimum_required(VERSION 3.22.1)
project(openbook_ipc_jni C)
add_library(openbook_server SHARED IMPORTED)
set_target_properties(openbook_server PROPERTIES IMPORTED_LOCATION
    "${CMAKE_CURRENT_SOURCE_DIR}/../../../build/openbook-ipc/${ANDROID_ABI}/libopenbook_server.so")
add_library(openbook_ipc_jni SHARED openbook_ipc_jni.c)
target_link_libraries(openbook_ipc_jni PRIVATE openbook_server)
