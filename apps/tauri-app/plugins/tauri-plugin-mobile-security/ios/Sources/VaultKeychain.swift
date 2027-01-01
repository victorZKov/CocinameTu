import Foundation
import LocalAuthentication
import Security

/// Llamadas al llavero de la caja fuerte. No depende de Tauri para poder probarlo en un simulador.
enum VaultKeychain {
    private static let service = "app.cocinametu.vault.v2"
    private static let legacyService = "app.cocinametu.vault"

    /// El sistema entrega el elemento solo después de identificarse. `nil` si el móvil no tiene código.
    static func accessControl() -> SecAccessControl? {
        guard LAContext().canEvaluatePolicy(.deviceOwnerAuthentication, error: nil) else { return nil }
        return SecAccessControlCreateWithFlags(
            nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .userPresence, nil)
    }

    static func store(keyId: String, secret: String, access: SecAccessControl) -> OSStatus {
        // El elemento anterior no exigía identificarse. Ninguna versión publicada guardó nada en él.
        SecItemDelete([
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: legacyService
        ] as CFDictionary)

        SecItemDelete(query(keyId) as CFDictionary)
        var addQuery = query(keyId)
        addQuery[kSecValueData as String] = Data(secret.utf8)
        addQuery[kSecAttrAccessControl as String] = access
        return SecItemAdd(addQuery as CFDictionary, nil)
    }

    /// Bloquea hasta que la persona responde, así que no se llama desde el hilo principal.
    static func read(keyId: String, context: LAContext) -> (status: OSStatus, data: Data?) {
        var readQuery = query(keyId)
        readQuery[kSecReturnData as String] = true
        readQuery[kSecMatchLimit as String] = kSecMatchLimitOne
        readQuery[kSecUseAuthenticationContext as String] = context
        var item: CFTypeRef?
        let status = SecItemCopyMatching(readQuery as CFDictionary, &item)
        return (status, item as? Data)
    }

    static func delete(keyId: String) -> OSStatus {
        SecItemDelete(query(keyId) as CFDictionary)
    }

    private static func query(_ keyId: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: keyId
        ]
    }
}
