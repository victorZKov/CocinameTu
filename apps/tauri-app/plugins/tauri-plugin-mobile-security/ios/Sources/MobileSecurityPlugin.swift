import Foundation
import LocalAuthentication
import Security
import Tauri
import UIKit

struct PromptArgs: Decodable {
    let title: String
    let reason: String
}

struct StoreSecretArgs: Decodable {
    let keyId: String
    let secret: String
    let title: String
    let reason: String
}

struct ReadSecretArgs: Decodable {
    let keyId: String
    let title: String
    let reason: String
}

struct DeleteSecretArgs: Decodable {
    let keyId: String
}

struct SetWakeLockArgs: Decodable {
    let enabled: Bool
}

struct ShareTextArgs: Decodable {
    let text: String
}

struct ShareFileArgs: Decodable {
    let path: String
    let mimeType: String
}

final class MobileSecurityPlugin: Plugin {
    private let keychainService = "app.cocinametu.vault"

    @objc public func status(_ invoke: Invoke) {
        let context = LAContext()
        var error: NSError?
        let hasBiometric = context.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &error)
        // Incluye el código del móvil, que es lo que usa `authenticateUser` si falla la cara.
        let canAuth = context.canEvaluatePolicy(.deviceOwnerAuthentication, error: nil)
        let kind: String
        switch context.biometryType {
        case .faceID where hasBiometric:
            kind = "face_id"
        case .touchID where hasBiometric:
            kind = "touch_id"
        default:
            kind = "none"
        }

        DispatchQueue.main.async {
            let wakeLock = UIApplication.shared.isIdleTimerDisabled
            invoke.resolve([
                "biometricsAvailable": canAuth,
                "biometricKind": kind,
                "secureStorageAvailable": true,
                "wakeLockActive": wakeLock
            ])
        }
    }

    @objc public func confirmBiometric(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(PromptArgs.self)
        authenticateUser(reason: args.reason) { success in
            if success {
                invoke.resolve()
            } else {
                invoke.reject("biometric_rejected")
            }
        }
    }

    @objc public func vaultStoreSecret(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(StoreSecretArgs.self)
        authenticateUser(reason: args.reason) { [weak self] success in
            guard let self = self, success else {
                invoke.reject("biometric_rejected")
                return
            }
            guard let secretData = args.secret.data(using: .utf8) else {
                invoke.reject("invalid_utf8")
                return
            }

            let deleteQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: self.keychainService,
                kSecAttrAccount as String: args.keyId
            ]
            SecItemDelete(deleteQuery as CFDictionary)

            let addQuery: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: self.keychainService,
                kSecAttrAccount as String: args.keyId,
                kSecValueData as String: secretData,
                kSecAttrAccessible as String: kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            ]
            let status = SecItemAdd(addQuery as CFDictionary, nil)
            if status == errSecSuccess {
                invoke.resolve()
            } else {
                invoke.reject("keychain_error_\(status)")
            }
        }
    }

    @objc public func vaultReadSecret(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ReadSecretArgs.self)
        authenticateUser(reason: args.reason) { [weak self] success in
            guard let self = self, success else {
                invoke.reject("biometric_rejected")
                return
            }

            let query: [String: Any] = [
                kSecClass as String: kSecClassGenericPassword,
                kSecAttrService as String: self.keychainService,
                kSecAttrAccount as String: args.keyId,
                kSecReturnData as String: true,
                kSecMatchLimit as String: kSecMatchLimitOne
            ]
            var item: CFTypeRef?
            let status = SecItemCopyMatching(query as CFDictionary, &item)
            if status == errSecItemNotFound {
                invoke.resolve(["secret": NSNull()])
            } else if status == errSecSuccess,
                      let data = item as? Data,
                      let value = String(data: data, encoding: .utf8) {
                invoke.resolve(["secret": value])
            } else {
                invoke.reject("keychain_error_\(status)")
            }
        }
    }

    @objc public func vaultDeleteSecret(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(DeleteSecretArgs.self)
        let query: [String: Any] = [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: keychainService,
            kSecAttrAccount as String: args.keyId
        ]
        let status = SecItemDelete(query as CFDictionary)
        invoke.resolve(["deleted": status == errSecSuccess])
    }

    @objc public func setWakeLock(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(SetWakeLockArgs.self)
        DispatchQueue.main.async {
            UIApplication.shared.isIdleTimerDisabled = args.enabled
            invoke.resolve(["enabled": args.enabled])
        }
    }

    @objc public func shareText(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ShareTextArgs.self)
        openShareMenu(invoke, item: args.text)
    }

    @objc public func shareFile(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ShareFileArgs.self)
        openShareMenu(invoke, item: URL(fileURLWithPath: args.path))
    }

    private func openShareMenu(_ invoke: Invoke, item: Any) {
        DispatchQueue.main.async {
            guard let presenter = self.manager.viewController else {
                invoke.reject("share_failed")
                return
            }
            let menu = UIActivityViewController(activityItems: [item], applicationActivities: nil)
            // En iPad el menú necesita un punto de la pantalla del que salir.
            menu.popoverPresentationController?.sourceView = presenter.view
            menu.popoverPresentationController?.sourceRect = CGRect(
                x: presenter.view.bounds.midX, y: presenter.view.bounds.maxY - 80, width: 1, height: 1)
            presenter.present(menu, animated: true) { invoke.resolve() }
        }
    }

    private func authenticateUser(reason: String, completion: @escaping (Bool) -> Void) {
        let context = LAContext()
        var error: NSError?
        if context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) {
            context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { ok, _ in
                completion(ok)
            }
        } else {
            completion(false)
        }
    }
}

@_cdecl("init_plugin_mobile_security")
func initPlugin() -> Plugin {
    return MobileSecurityPlugin()
}
