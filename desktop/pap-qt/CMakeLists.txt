# SPDX-License-Identifier: Apache-2.0
# pap-qt: the Qt 6 provider plugin for the Plutos Agent Protocol (PAP).
#   cmake -S desktop/pap-qt -B build && cmake --build build
# builds build/plugins/accessiblebridge/libpap-qt.so (put build/plugins on
# QT_PLUGIN_PATH) and pap-qt-ring-check, the test of the C ring against the
# Rust consumer (desktop/docker/cc-tests/t_pap_qt.sh).
# Needs Qt 6 (Core, Gui and its private headers, for the window's
# wl_surface; Widgets, for a widget window's objects and tree views),
# wayland-client and wayland-scanner, and libprotobuf-c. The protobuf-c
# bindings are committed (src/pap.pb-c.*; regen.sh).
cmake_minimum_required(VERSION 3.22)
project(pap-qt LANGUAGES C CXX)

set(CMAKE_C_STANDARD 11)
set(CMAKE_CXX_STANDARD 17)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
set(CMAKE_AUTOMOC ON)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE RelWithDebInfo)
endif()

find_package(Qt6 6.5 REQUIRED COMPONENTS Core Gui Widgets)
find_package(Qt6 REQUIRED COMPONENTS GuiPrivate)
find_package(PkgConfig REQUIRED)
pkg_check_modules(WAYLAND_CLIENT REQUIRED IMPORTED_TARGET wayland-client)
pkg_check_modules(PROTOBUF_C REQUIRED IMPORTED_TARGET libprotobuf-c)
find_program(WAYLAND_SCANNER wayland-scanner REQUIRED)

set(PROTOCOL ${CMAKE_CURRENT_SOURCE_DIR}/../../os/pikko-labwc/protocols/plutos-agent-v1.xml)
set(GEN ${CMAKE_CURRENT_BINARY_DIR}/gen)
file(MAKE_DIRECTORY ${GEN})
add_custom_command(
  OUTPUT ${GEN}/plutos-agent-v1-client-protocol.h ${GEN}/plutos-agent-v1-protocol.c
  COMMAND ${WAYLAND_SCANNER} client-header ${PROTOCOL} ${GEN}/plutos-agent-v1-client-protocol.h
  COMMAND ${WAYLAND_SCANNER} private-code ${PROTOCOL} ${GEN}/plutos-agent-v1-protocol.c
  DEPENDS ${PROTOCOL}
  VERBATIM)
# Generated before anything of the plugin compiles (its header too).
add_custom_target(pap-qt-protocol
  DEPENDS ${GEN}/plutos-agent-v1-client-protocol.h ${GEN}/plutos-agent-v1-protocol.c)

set(WARN -Wall -Wextra)

# The ring, shared by the plugin and its test.
add_library(pap-ring STATIC src/ring.c)
set_target_properties(pap-ring PROPERTIES POSITION_INDEPENDENT_CODE ON)
target_compile_options(pap-ring PRIVATE ${WARN})

add_library(pap-qt MODULE
  src/plugin.cpp
  src/bridge.cpp
  src/tree.cpp
  src/pap.pb-c.c
  ${GEN}/plutos-agent-v1-protocol.c)
add_dependencies(pap-qt pap-qt-protocol)
target_include_directories(pap-qt PRIVATE src ${GEN})
target_compile_options(pap-qt PRIVATE "$<$<COMPILE_LANGUAGE:CXX>:${WARN}>")
target_link_libraries(pap-qt PRIVATE
  Qt6::Core Qt6::Gui Qt6::Widgets Qt6::GuiPrivate
  PkgConfig::WAYLAND_CLIENT PkgConfig::PROTOBUF_C pap-ring)
set_target_properties(pap-qt PROPERTIES
  PREFIX "lib"
  LIBRARY_OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/plugins/accessiblebridge)

add_executable(pap-qt-ring-check tests/ring_check.c)
target_compile_options(pap-qt-ring-check PRIVATE ${WARN})
target_link_libraries(pap-qt-ring-check PRIVATE pap-ring)
