// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "tauri-plugin-local-speech",
    platforms: [
        .iOS(.v15)
    ],
    products: [
        .library(
            name: "tauri-plugin-local-speech",
            type: .static,
            targets: ["tauri-plugin-local-speech"]
        )
    ],
    dependencies: [
        .package(name: "Tauri", path: "../.tauri/tauri-api")
    ],
    targets: [
        .target(
            name: "tauri-plugin-local-speech",
            dependencies: [
                .byName(name: "Tauri")
            ],
            path: "Sources"
        )
    ]
)
