// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "tauri-plugin-local-ai",
    platforms: [
        .iOS(.v15)
    ],
    products: [
        .library(
            name: "tauri-plugin-local-ai",
            type: .static,
            targets: ["tauri-plugin-local-ai"]
        )
    ],
    dependencies: [
        .package(name: "Tauri", path: "../.tauri/tauri-api")
    ],
    targets: [
        .target(
            name: "tauri-plugin-local-ai",
            dependencies: [
                .byName(name: "Tauri")
            ],
            path: "Sources"
        )
    ]
)
