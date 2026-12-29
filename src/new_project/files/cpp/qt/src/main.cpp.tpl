#include <QApplication>
#include <QLabel>
#include <QVBoxLayout>

#include "counter.hpp"

int main(int argc, char* argv[]) {
    QApplication app(argc, argv);
    QWidget window;
    window.setWindowTitle("{{kebab}}");
    auto* column = new QVBoxLayout(&window);
    column->addWidget(new QLabel("Hello, world!"));
    column->addWidget(new Counter);
    window.resize(480, 240);
    window.show();
    return QApplication::exec();
}
