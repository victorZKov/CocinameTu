// swift-tools-version:5.9
import PackageDescription

let package = Package(
    name: "tauri-plugin-local-ocr",
    platforms: [
        .iOS(.v15)
    ],
    products: [
        .library(
            name: "tauri-plugin-local-ocr",
            type: .static,
            targets: ["tauri-plugin-local-ocr"]
        )
    ],
    dependencies: [
        .package(name: "Tauri", path: "../.tauri/tauri-api")
    ],
    targets: [
        .target(
            name: "tauri-plugin-local-ocr",
            dependencies: [
                .byName(name: "Tauri")
            ],
            path: "Sources"
        )
    ]
)
