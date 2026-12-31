// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "tauri-plugin-mobile-security",
    platforms: [
        .iOS(.v15)
    ],
    products: [
        .library(
            name: "tauri-plugin-mobile-security",
            type: .static,
            targets: ["tauri-plugin-mobile-security"]
        )
    ],
    dependencies: [
        .package(name: "Tauri", path: "../.tauri/tauri-api")
    ],
    targets: [
        .target(
            name: "tauri-plugin-mobile-security",
            dependencies: [
                .byName(name: "Tauri")
            ],
            path: "Sources"
        )
    ]
)
