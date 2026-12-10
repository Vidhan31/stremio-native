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
        case AvatarLetterRole:
            return profile.name.left(1).toUpper();
        case HasPinRole:
            return profile.hasPin;
        case CanManageAddonsRole:
            return profile.canManageAddons;
        case LockedRole:
            return profile.locked;
        case AvatarRole:
            return profile.avatar;
        case GravatarRole:
            return profile.gravatar;
        case IsMasterRole:
            return profile.isMaster;
        case SelectedRole:
            return profile.selected;
        default:
            return {};
    }
}

QHash<int, QByteArray> ProfileListModel::roleNames() const {
    return {
        {ProfileIdRole, "profileId"},
        {NameRole, "name"},
        {AvatarLetterRole, "avatarLetter"},
        {HasPinRole, "hasPin"},
        {CanManageAddonsRole, "canManageAddons"},
        {LockedRole, "locked"},
        {AvatarRole, "avatar"},
        {GravatarRole, "gravatar"},
        {IsMasterRole, "isMaster"},
        {SelectedRole, "selected"},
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
