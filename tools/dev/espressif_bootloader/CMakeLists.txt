# ESP-IDF project that builds only the second-stage bootloader of a board, with
# the examples/boards/BOARD/bootloader/sdkconfig.defaults of that board.
# tools/dev/build_espressif_bootloader.sh runs it. The application of this
# project is never used: the Xila firmware is the application.
cmake_minimum_required(VERSION 3.22)
set(COMPONENTS main)
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(xila-bootloader)
