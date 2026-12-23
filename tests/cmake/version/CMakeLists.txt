# SPDX-License-Identifier: GPL-3.0-or-later
# A small project that uses the version as the firmware build does: Version.h
# in the source, the version in the name of the image copy and in
# mupp-build.json. ../VersionCase.cmake copies it into a git repository.
cmake_minimum_required(VERSION 3.21)
include(cmake/generate_version.cmake)
project(mupp-version-fixture CXX)
mupp_add_version_target()
file(WRITE "${CMAKE_CURRENT_BINARY_DIR}/mupp-build.json.in" "@FIRMWARE_VERSION@\n")

add_executable(app main.cpp)
target_include_directories(app PRIVATE ${CMAKE_CURRENT_BINARY_DIR})
add_dependencies(app mupp-version)
add_custom_command(TARGET app POST_BUILD
        COMMAND $<TARGET_FILE:app> img.bin img.hex
        COMMAND ${CMAKE_COMMAND} -DIMAGE=img -DLIMIT=1000 -DCOPY=copy -P ${PROJECT_SOURCE_DIR}/cmake/ImageSize.cmake
        VERBATIM)
