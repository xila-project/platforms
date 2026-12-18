# ESP-IDF project that builds only the second-stage bootloader of the board.
# tools/dev/build_espressif_bootloader.sh runs it. The application of this
# project is never used: the Xila firmware is the application.
cmake_minimum_required(VERSION 3.22)
set(COMPONENTS main)
include($ENV{IDF_PATH}/tools/cmake/project.cmake)
project(wt32-sc01-plus-bootloader)
