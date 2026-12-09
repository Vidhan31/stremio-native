#include "AddonListModel.h"

#include "ThemeHelper.h"

namespace stremio::qt {

namespace {

bool addonEntriesEqual(const AddonItemEntry& lhs, const AddonItemEntry& rhs) {
    return lhs.id == rhs.id && lhs.name == rhs.name && lhs.version == rhs.version &&
           lhs.description == rhs.description && lhs.logoUrl == rhs.logoUrl && lhs.isInstalled == rhs.isInstalled &&
           lhs.transportUrl == rhs.transportUrl && lhs.configurationUrl == rhs.configurationUrl &&
           lhs.typesLabel == rhs.typesLabel && lhs.configurable == rhs.configurable &&
           lhs.configurationRequired == rhs.configurationRequired && lhs.supportsMovie == rhs.supportsMovie &&
           lhs.supportsSeries == rhs.supportsSeries && lhs.supportsAnime == rhs.supportsAnime &&
           lhs.supportsTv == rhs.supportsTv && lhs.adult == rhs.adult && lhs.p2p == rhs.p2p &&
           lhs.official == rhs.official && lhs.protectedAddon == rhs.protectedAddon;
}

} // namespace

AddonListModel::AddonListModel(QObject* parent)
    : QAbstractListModel(parent) { }

int AddonListModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_items.size());
}

QVariant AddonListModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_items.size()) {
        return {};
    }
    const auto& item = m_items.at(index.row());
    switch (role) {
        case AddonIdRole:
            return item.id;
        case NameRole:
            return item.name;
        case VersionRole:
            return item.version;
        case DescriptionRole:
            return item.description;
        case LogoUrlRole:
            return item.logoUrl;
        case LogoSourceRole:
            return encodeMediaImageUrl(item.logoUrl);
        case IsInstalledRole:
            return item.isInstalled;
        case TransportUrlRole:
            return item.transportUrl;
        case ConfigurationUrlRole:
            return item.configurationUrl;
        case TypesLabelRole:
            return item.typesLabel;
        case ConfigurableRole:
            return item.configurable;
        case ConfigurationRequiredRole:
            return item.configurationRequired;
        case SupportsMovieRole:
            return item.supportsMovie;
        case SupportsSeriesRole:
            return item.supportsSeries;
        case SupportsAnimeRole:
            return item.supportsAnime;
        case SupportsTvRole:
            return item.supportsTv;
        case AdultRole:
            return item.adult;
        case P2pRole:
            return item.p2p;
        case OfficialRole:
            return item.official;
        case ProtectedAddonRole:
            return item.protectedAddon;
        default:
            return {};
    }
}

QHash<int, QByteArray> AddonListModel::roleNames() const {
    return {
        {AddonIdRole, "addonId"},
        {NameRole, "name"},
        {VersionRole, "version"},
        {DescriptionRole, "description"},
        {LogoUrlRole, "logoUrl"},
        {LogoSourceRole, "logoSource"},
        {IsInstalledRole, "isInstalled"},
        {TransportUrlRole, "transportUrl"},
        {ConfigurationUrlRole, "configurationUrl"},
        {TypesLabelRole, "typesLabel"},
        {ConfigurableRole, "configurable"},
        {ConfigurationRequiredRole, "configurationRequired"},
        {SupportsMovieRole, "supportsMovie"},
        {SupportsSeriesRole, "supportsSeries"},
        {SupportsAnimeRole, "supportsAnime"},
        {SupportsTvRole, "supportsTv"},
        {AdultRole, "adult"},
        {P2pRole, "p2p"},
        {OfficialRole, "official"},
        {ProtectedAddonRole, "protectedAddon"},
    };
}

int AddonListModel::count() const {
    return static_cast<int>(m_items.size());
}

void AddonListModel::setItems(const QVector<AddonItemEntry>& items) {
    const int previousCount = count();
    if (m_items.size() == items.size()) {
        for (int i = 0; i < items.size(); ++i) {
            if (!addonEntriesEqual(m_items.at(i), items.at(i))) {
                m_items[i] = items.at(i);
                const QModelIndex modelIdx = index(i, 0);
                emit dataChanged(modelIdx, modelIdx);
            }
        }
        return;
    }

    if (items.size() > m_items.size()) {
        bool prefixMatches = true;
        for (int i = 0; i < m_items.size(); ++i) {
            if (m_items.at(i).transportUrl != items.at(i).transportUrl) {
                prefixMatches = false;
                break;
            }
        }
        if (prefixMatches) {
            for (int i = 0; i < m_items.size(); ++i) {
                if (!addonEntriesEqual(m_items.at(i), items.at(i))) {
                    m_items[i] = items.at(i);
                    const QModelIndex modelIdx = index(i, 0);
                    emit dataChanged(modelIdx, modelIdx);
                }
            }
            const int firstNew = static_cast<int>(m_items.size());
            const int lastNew = static_cast<int>(items.size()) - 1;
            beginInsertRows(QModelIndex(), firstNew, lastNew);
            for (int i = firstNew; i <= lastNew; ++i) {
                m_items.append(items.at(i));
            }
            endInsertRows();
            if (previousCount != count()) {
                emit countChanged();
            }
            return;
        }
    }

    beginResetModel();
    m_items = items;
    endResetModel();
    if (previousCount != count()) {
        emit countChanged();
    }
}

void AddonListModel::clear() {
    if (m_items.isEmpty()) {
        return;
    }
    beginResetModel();
    m_items.clear();
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
