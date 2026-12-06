#include "DiscoverFilterModel.h"

namespace stremio::qt {

DiscoverFilterModel::DiscoverFilterModel(QObject* parent)
    : QAbstractListModel(parent) { }

int DiscoverFilterModel::rowCount(const QModelIndex& parent) const {
    return parent.isValid() ? 0 : static_cast<int>(m_options.size());
}

QVariant DiscoverFilterModel::data(const QModelIndex& index, int role) const {
    if (!index.isValid() || index.row() < 0 || index.row() >= m_options.size()) {
        return {};
    }
    const auto& opt = m_options.at(index.row());
    switch (role) {
        case ExtraNameRole:
            return opt.extraName;
        case ExtraLabelRole:
            return opt.extraLabel;
        case OptionValueRole:
            return opt.value;
        case LabelRole:
            return opt.label;
        case SelectedRole:
            return opt.selected;
        default:
            return {};
    }
}

QHash<int, QByteArray> DiscoverFilterModel::roleNames() const {
    return {
        {ExtraNameRole, "extraName"}, {ExtraLabelRole, "extraLabel"},   {OptionValueRole, "optionValue"},
        {LabelRole, "label"},         {SelectedRole, "optionSelected"},
    };
}

int DiscoverFilterModel::count() const {
    return static_cast<int>(m_options.size());
}

void DiscoverFilterModel::setOptions(const QVector<DiscoverExtraOptionEntry>& options) {
    const int prevCount = count();
    beginResetModel();
    m_options = options;
    endResetModel();
    if (count() != prevCount) {
        emit countChanged();
    }
}

void DiscoverFilterModel::clear() {
    if (m_options.isEmpty()) {
        return;
    }
    beginResetModel();
    m_options.clear();
    endResetModel();
    emit countChanged();
}

} // namespace stremio::qt
