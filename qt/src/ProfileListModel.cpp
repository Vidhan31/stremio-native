#include "ProfileListModel.h"

namespace stremio::qt {

ProfileListModel::ProfileListModel(QObject* parent)
    : QAbstractListModel(parent) { }

int ProfileListModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_profiles.size());
}

QVariant ProfileListModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_profiles.size()) {
        return {};
    }
    const auto& profile = m_profiles.at(index.row());
    switch (role) {
        case ProfileIdRole:
            return profile.id;
        case NameRole:
            return profile.name;
        case AvatarRole:
            return profile.avatar;
        case AvatarLetterRole:
            if (!profile.avatar.isEmpty()) {
                return profile.avatar.left(1).toUpper();
            }
            return profile.name.left(1).toUpper();
        case RoleNameRole:
            return profile.role;
        case HasPinRole:
            return profile.hasPin;
        default:
            return {};
    }
}

QHash<int, QByteArray> ProfileListModel::roleNames() const {
    return {
        {ProfileIdRole, "profileId"},       {NameRole, "name"},     {AvatarRole, "avatar"},
        {AvatarLetterRole, "avatarLetter"}, {RoleNameRole, "role"}, {HasPinRole, "hasPin"},
    };
}

int ProfileListModel::count() const {
    return static_cast<int>(m_profiles.size());
}

void ProfileListModel::setProfiles(const QVector<ProfileEntry>& profiles) {
    const int prevCount = count();
    beginResetModel();
    m_profiles = profiles;
    endResetModel();
    if (count() != prevCount) {
        emit countChanged();
    }
}

} // namespace stremio::qt
