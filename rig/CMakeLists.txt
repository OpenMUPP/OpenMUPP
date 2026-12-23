# SPDX-License-Identifier: GPL-3.0-or-later
# The images of the factory test rig. The top-level CMakeLists.txt adds this
# directory with MUPP_RIG=ON, after the vendor libraries and
# art-build-config. BOARD selects the image:
#
# - ydch32v307: the rig firmware (docs/rig-firmware.md)
# - openmuppv1: the DUT test image (docs/rig-dut-image.md)
#
# Each image starts at 0x08000000, without a bootloader: write it with
# wchisp or a WCH-Link probe.

if (BOARD STREQUAL "openmuppv1")
    set(_name openmupp-dut)
    set(_what "the DUT test image")
    set(_sources
            dut/main.cpp
            dut/DutBoard.cpp
            dut/DutCommands.cpp
            dut/DutGate.cpp
            firmware/RigUsb.cpp
            # The target supply and VPP with their safety rules
            ${PROJECT_SOURCE_DIR}/src/board/BoardPower.cpp
            ${PROJECT_SOURCE_DIR}/src/board/BoardVpp.cpp
            ${PROJECT_SOURCE_DIR}/src/protocol/TargetPower.cpp
            ${PROJECT_SOURCE_DIR}/src/protocol/Vpp.cpp)
else ()
    set(_name openmupp-rig)
    set(_what "the rig firmware")
    set(_sources
            firmware/main.cpp
            firmware/DigitalTest.cpp
            firmware/RigBoard.cpp
            firmware/RigLink.cpp
            firmware/RigUsb.cpp)
endif ()
set(_target ${_name}.elf)

add_executable(${_target}
        ${_sources}
        # The clocks, the safe state of the board pins, and no heap
        ${PROJECT_SOURCE_DIR}/src/initialize_hardware.cpp
        ${PROJECT_SOURCE_DIR}/src/NoHeap.cpp
)
add_dependencies(${_target} mupp-version)
target_include_directories(${_target} PRIVATE ${CMAKE_CURRENT_SOURCE_DIR} ${PROJECT_INCLUDE_DIRS})
# system-stm32 and ch32v00x-system are OBJECT libraries: the image links them directly
target_link_libraries(${_target} PRIVATE art-build-config art::core ${MUPP_VENDOR_LIBS})
target_link_options(${_target} PRIVATE -Wl,-Map,${_name}.map)
set_target_properties(${_target} PROPERTIES LINK_DEPENDS "${MUPP_LDSCRIPT_DIR}/${MUPP_LDSCRIPT};${MUPP_LDSCRIPT_DIR}/sections.ld")

ADD_DUMP_TARGET(${_target})
PRINT_SIZE_OF_TARGETS(${_target})

set(_file ${_name}-${BOARD}-${CMAKE_BUILD_TYPE})
add_custom_command(TARGET ${_target} POST_BUILD
        COMMAND ${CMAKE_OBJCOPY} -Oihex $<TARGET_FILE:${_target}> ${_name}.hex
        COMMAND ${CMAKE_OBJCOPY} -Obinary $<TARGET_FILE:${_target}> ${_name}.bin
        COMMAND ${CMAKE_COMMAND} -DIMAGE=${_name} -DLIMIT=${MUPP_FLASH_SIZE} -DCOPY=${_file}
            -DSTRICT=${MUPP_STRICT_SIZE} -P ${PROJECT_SOURCE_DIR}/cmake/ImageSize.cmake
        WORKING_DIRECTORY ${PROJECT_BINARY_DIR}
        COMMENT "Building ${_name}.hex, .bin and the copies with the version in the name"
        VERBATIM)

# The size check of CI (ci/compile-preset.sh): the whole flash
file(WRITE "${PROJECT_BINARY_DIR}/mupp-images.txt" "${_name}.bin ${MUPP_FLASH_SIZE}\n")

MESSAGE(STATUS "Building ${_what} ${FIRMWARE_VERSION} (${CMAKE_BUILD_TYPE}) for board ${BOARD}")
