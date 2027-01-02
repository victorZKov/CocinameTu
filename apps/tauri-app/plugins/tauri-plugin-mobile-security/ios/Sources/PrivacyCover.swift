import UIKit

/// Tapa el contenido mientras la aplicación no está activa, para que no salga en la imagen que el
/// sistema guarda para el selector de aplicaciones. Solo se usa desde el hilo principal.
final class PrivacyCover {
    private let window: () -> UIWindow?
    private var enabled = false
    private var observers: [NSObjectProtocol] = []
    private var cover: UIView?

    init(window: @escaping () -> UIWindow?) {
        self.window = window
    }

    func setEnabled(_ value: Bool) {
        enabled = value
        if !value {
            hide()
        }
        guard observers.isEmpty else {
            return
        }
        let center = NotificationCenter.default
        observers = [
            center.addObserver(
                forName: UIApplication.willResignActiveNotification, object: nil, queue: .main
            ) { [weak self] _ in self?.show() },
            center.addObserver(
                forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main
            ) { [weak self] _ in self?.hide() },
        ]
    }

    private func show() {
        guard enabled, cover == nil, let window = window() else {
            return
        }
        let view = UIView(frame: window.bounds)
        view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.backgroundColor = UIColor(red: 250 / 255, green: 248 / 255, blue: 245 / 255, alpha: 1)
        // Face ID y los permisos también dejan la aplicación inactiva: la cubierta no recibe toques.
        view.isUserInteractionEnabled = false

        let name = UILabel()
        name.text = "CocinameTu"
        name.font = UIFont.preferredFont(forTextStyle: .largeTitle)
        name.textColor = UIColor(red: 30 / 255, green: 25 / 255, blue: 22 / 255, alpha: 1)
        name.translatesAutoresizingMaskIntoConstraints = false
        view.addSubview(name)
        NSLayoutConstraint.activate([
            name.centerXAnchor.constraint(equalTo: view.centerXAnchor),
            name.centerYAnchor.constraint(equalTo: view.centerYAnchor),
        ])

        window.addSubview(view)
        cover = view
    }

    private func hide() {
        cover?.removeFromSuperview()
        cover = nil
    }
}
