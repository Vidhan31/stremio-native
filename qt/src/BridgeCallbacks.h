#pragma once

#include "rust/cxx.h"

#include <cstddef>

namespace stremio::bridge {

struct ProfileItem;

void on_ui_loading(std::size_t receiver, bool loading);
void on_session_started(std::size_t receiver, bool ok, rust::Str error);
void on_local_profiles_updated(std::size_t receiver, rust::Slice<const ProfileItem> profiles, rust::Str selected_id);
void on_profile_picker_state(std::size_t receiver, bool open, rust::Str error);
void on_ui_quit(std::size_t receiver);

} // namespace stremio::bridge
