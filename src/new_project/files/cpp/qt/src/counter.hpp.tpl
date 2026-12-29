#pragma once

#include <QPushButton>

class Counter : public QPushButton {
    Q_OBJECT

public:
    explicit Counter(QWidget* parent = nullptr);

private:
    void add();

    int count = 0;
};
