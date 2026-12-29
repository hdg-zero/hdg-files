# Module QML de hdg-files : ce que Quickshell ne donne pas encore.
cmake_minimum_required(VERSION 3.25)
project(hdg-files-native LANGUAGES C CXX)

set(CMAKE_CXX_STANDARD 20)
set(CMAKE_CXX_STANDARD_REQUIRED ON)
if(NOT CMAKE_BUILD_TYPE)
  set(CMAKE_BUILD_TYPE Release)
endif()

find_package(Qt6 6.8 REQUIRED COMPONENTS Gui Qml Quick)
qt_standard_project_setup(REQUIRES 6.8)
find_package(PkgConfig REQUIRED)
pkg_check_modules(Wayland REQUIRED IMPORTED_TARGET wayland-client)
pkg_get_variable(protocols wayland-protocols pkgdatadir)
find_program(scanner wayland-scanner REQUIRED)

set(xml ${protocols}/unstable/xdg-foreign/xdg-foreign-unstable-v2.xml)
add_custom_command(OUTPUT xdg-foreign.h
  COMMAND ${scanner} client-header ${xml} xdg-foreign.h DEPENDS ${xml})
add_custom_command(OUTPUT xdg-foreign.c
  COMMAND ${scanner} private-code ${xml} xdg-foreign.c DEPENDS ${xml})

qt_add_qml_module(hdg-files-native
  URI HdgFiles
  VERSION 1.0
  OUTPUT_DIRECTORY ${CMAKE_BINARY_DIR}/HdgFiles
  PLUGIN_TARGET hdg-files-native  # une seule bibliothèque
  SOURCES window_link.cpp window_link.hpp xdg-foreign.c xdg-foreign.h)
target_include_directories(hdg-files-native PRIVATE ${CMAKE_CURRENT_BINARY_DIR})
target_compile_options(hdg-files-native PRIVATE $<$<COMPILE_LANGUAGE:CXX>:-Wall -Wextra>)
target_link_libraries(hdg-files-native PRIVATE Qt6::Gui Qt6::Quick PkgConfig::Wayland)
