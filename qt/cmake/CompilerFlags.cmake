if(TARGET stremio_compiler_flags)
    return()
endif()

include(CheckCompilerFlag)
include(CheckLinkerFlag)

add_library(stremio_compiler_flags INTERFACE)
add_library(stremio::compiler_flags ALIAS stremio_compiler_flags)

target_compile_features(stremio_compiler_flags INTERFACE cxx_std_20)

if(MSVC)
    target_compile_options(stremio_compiler_flags INTERFACE
        /W4
        /permissive-
        /utf-8
        /Zc:__cplusplus
        $<$<CONFIG:Release>:/O2>
    )
elseif(CMAKE_CXX_COMPILER_ID STREQUAL "GNU" OR CMAKE_CXX_COMPILER_ID STREQUAL "Clang")
    target_compile_options(stremio_compiler_flags INTERFACE
        -Wall
        -Wextra
        -Wpedantic
        $<$<COMPILE_LANGUAGE:CXX>:-Wnon-virtual-dtor>
        $<$<COMPILE_LANGUAGE:CXX>:-Woverloaded-virtual>
        -Wformat=2
        -Wimplicit-fallthrough
        -Wnull-dereference
        $<$<CONFIG:Release>:-O3>
        $<$<CONFIG:RelWithDebInfo>:-O2>
        $<$<CONFIG:RelWithDebInfo>:-g>
        $<$<CONFIG:Release,RelWithDebInfo>:-ffunction-sections>
        $<$<CONFIG:Release,RelWithDebInfo>:-fdata-sections>
        $<$<CONFIG:Release,RelWithDebInfo>:-fno-semantic-interposition>
        $<$<CONFIG:Release,RelWithDebInfo>:-U_FORTIFY_SOURCE>
        $<$<CONFIG:Release,RelWithDebInfo>:-D_FORTIFY_SOURCE=3>
    )

    check_compiler_flag(CXX "-Wformat-security" STREMIO_HAS_WFORMAT_SECURITY)
    if(STREMIO_HAS_WFORMAT_SECURITY)
        target_compile_options(stremio_compiler_flags INTERFACE -Wformat-security)
    endif()

    check_compiler_flag(CXX "-fstack-protector-strong" STREMIO_HAS_STACK_PROTECTOR_STRONG)
    if(STREMIO_HAS_STACK_PROTECTOR_STRONG)
        target_compile_options(stremio_compiler_flags INTERFACE -fstack-protector-strong)
    endif()

    check_compiler_flag(CXX "-fstack-clash-protection" STREMIO_HAS_STACK_CLASH_PROTECTION)
    if(STREMIO_HAS_STACK_CLASH_PROTECTION)
        target_compile_options(stremio_compiler_flags INTERFACE -fstack-clash-protection)
    endif()

    check_compiler_flag(CXX "-fcf-protection=full" STREMIO_HAS_CF_PROTECTION)
    if(STREMIO_HAS_CF_PROTECTION)
        target_compile_options(stremio_compiler_flags INTERFACE -fcf-protection=full)
    endif()

    # Position Independent Executables (PIE) without -fPIE: on GCC, -fPIE enables
    # direct-extern-access codegen against Qt shared-library data (such as
    # QCoreApplication::self), causing COPY relocations that shadow Qt's copy.
    # Forcing -fPIC ensures GOT access everywhere while keeping -pie at link time.
    if(UNIX AND NOT APPLE)
        target_compile_options(stremio_compiler_flags INTERFACE -fPIC)
        check_linker_flag(CXX "-pie" STREMIO_HAS_PIE)
        if(STREMIO_HAS_PIE)
            target_link_options(stremio_compiler_flags INTERFACE -pie)
        endif()

        check_linker_flag(CXX "LINKER:-z,relro" STREMIO_HAS_RELRO)
        if(STREMIO_HAS_RELRO)
            target_link_options(stremio_compiler_flags INTERFACE
                $<$<CONFIG:Release,RelWithDebInfo>:LINKER:-z,relro>
            )
        endif()

        check_linker_flag(CXX "LINKER:-z,now" STREMIO_HAS_BIND_NOW)
        if(STREMIO_HAS_BIND_NOW)
            target_link_options(stremio_compiler_flags INTERFACE
                $<$<CONFIG:Release,RelWithDebInfo>:LINKER:-z,now>
            )
        endif()

        check_linker_flag(CXX "LINKER:-z,noexecstack" STREMIO_HAS_NOEXECSTACK)
        if(STREMIO_HAS_NOEXECSTACK)
            target_link_options(stremio_compiler_flags INTERFACE
                $<$<CONFIG:Release,RelWithDebInfo>:LINKER:-z,noexecstack>
            )
        endif()

        check_linker_flag(CXX "LINKER:--gc-sections" STREMIO_HAS_GC_SECTIONS)
        if(STREMIO_HAS_GC_SECTIONS)
            target_link_options(stremio_compiler_flags INTERFACE
                $<$<CONFIG:Release,RelWithDebInfo>:LINKER:--gc-sections>
            )
        endif()

        check_linker_flag(CXX "LINKER:--as-needed" STREMIO_HAS_AS_NEEDED)
        if(STREMIO_HAS_AS_NEEDED)
            target_link_options(stremio_compiler_flags INTERFACE
                $<$<CONFIG:Release,RelWithDebInfo>:LINKER:--as-needed>
            )
        endif()
    endif()

    target_compile_definitions(stremio_compiler_flags INTERFACE
        QT_DISABLE_DEPRECATED_UP_TO=0x060C00
        QT_NO_CAST_FROM_ASCII
        QT_NO_CAST_TO_ASCII
        QT_NO_NARROWING_CONVERSIONS_IN_CONNECT
        $<$<CONFIG:Release>:QT_NO_DEBUG_OUTPUT>
        $<$<CONFIG:Release>:QT_NO_INFO_OUTPUT>
        $<$<CONFIG:Release,RelWithDebInfo>:QT_USE_QSTRINGBUILDER>
    )

    option(ENABLE_FAST_LINKER "Use mold or lld linker when available" ON)
    if(ENABLE_FAST_LINKER AND UNIX AND NOT APPLE)
        find_program(STREMIO_MOLD_BIN mold)
        if(STREMIO_MOLD_BIN)
            check_linker_flag(CXX "-fuse-ld=mold" STREMIO_HAS_LD_MOLD)
        endif()
        if(STREMIO_HAS_LD_MOLD)
            target_link_options(stremio_compiler_flags INTERFACE -fuse-ld=mold)
            message(STATUS "Using fast linker: mold (${STREMIO_MOLD_BIN})")
        else()
            find_program(STREMIO_LLD_BIN ld.lld)
            if(STREMIO_LLD_BIN)
                check_linker_flag(CXX "-fuse-ld=lld" STREMIO_HAS_LD_LLD)
            endif()
            if(STREMIO_HAS_LD_LLD)
                target_link_options(stremio_compiler_flags INTERFACE -fuse-ld=lld)
                message(STATUS "Using fast linker: lld (${STREMIO_LLD_BIN})")
            endif()
        endif()
    endif()
endif()

find_program(CCACHE_PROGRAM ccache)
if(CCACHE_PROGRAM)
    set(CMAKE_C_COMPILER_LAUNCHER "${CCACHE_PROGRAM}" CACHE STRING "C compiler launcher" FORCE)
    set(CMAKE_CXX_COMPILER_LAUNCHER "${CCACHE_PROGRAM}" CACHE STRING "CXX compiler launcher" FORCE)
    message(STATUS "Using ccache compiler launcher: ${CCACHE_PROGRAM}")
endif()

if(EXISTS "${CMAKE_CURRENT_LIST_DIR}/Sanitizers.cmake")
    include("${CMAKE_CURRENT_LIST_DIR}/Sanitizers.cmake")
endif()
