#pragma once

#include "rust/cxx.h"

#include <cstddef>

namespace stremio::bridge {

void on_ui_loading(std::size_t receiver, bool loading);
void on_session_started(std::size_t receiver, bool ok, rust::Str error);
void on_ui_quit(std::size_t receiver);

} // namespace stremio::bridge
