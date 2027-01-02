import AVFoundation
import Foundation
import Speech
import Tauri
import UIKit
import os.log

// Dictado con transcripción en el dispositivo.
//
// Este código solo abre el micrófono y entrega lo que reconoce el motor. Las reglas de la sesión
// (encadenar, pausar por silencio, detener, cancelar) están en Rust, en `session.rs`.
//
// Motores, por orden de preferencia:
// 1. iOS 26 o posterior: `SpeechAnalyzer` con `SpeechTranscriber` o `DictationTranscriber`.
// 2. `SFSpeechRecognizer`, solo si `supportsOnDeviceRecognition` es `true` y siempre con
//    `requiresOnDeviceRecognition = true`. Sin esa propiedad el sistema puede enviar el audio a
//    los servidores de Apple, así que no hay ninguna ruta que la deje en `false`.
//
// El audio no se guarda en disco ni sale del dispositivo: los búferes del micrófono pasan
// directamente al motor. Los registros llevan códigos de error, nunca el texto dictado.

// Mismos textos que `SpeechEngineKind` y los códigos de error del lado Rust.
private let engineSpeechAnalyzer = "ios_speech_analyzer"
private let engineSFOnDevice = "ios_sf_on_device"

/// Tiempo que `stopCapture` espera el texto definitivo del audio que el motor ya tiene.
private let finalTextWait: TimeInterval = 1.2
/// Separación mínima entre dos avisos de nivel de sonido.
private let levelInterval: TimeInterval = 0.08
/// Tiempo máximo que `prepareModel` espera la descarga del modelo antes de devolver el estado.
private let downloadWait: TimeInterval = 300

private let speechLog = OSLog(
    subsystem: Bundle.main.bundleIdentifier ?? "local-speech", category: "LocalSpeech")

private func logFailure(_ message: String) {
    os_log("%{public}@", log: speechLog, type: .error, message)
}

// MARK: - Mensajes entre Rust y Swift

struct LocaleArgs: Decodable {
    let locale: String
}

struct StartCaptureArgs: Decodable {
    let locale: String
    let captureId: UInt64
    let channel: Channel
}

struct ContinueRecognitionArgs: Decodable {
    let captureId: UInt64
}

struct StopCaptureArgs: Decodable {
    let finalize: Bool
}

private enum FailureCode: String {
    case permissionDenied = "permission_denied"
    case speechPermissionDenied = "speech_permission_denied"
    case modelMissing = "model_missing"
    case unsupported = "unsupported"
    case engineFailure = "engine_failure"
}

private struct CaptureError: Error {
    let code: FailureCode
    /// Detalle técnico para el registro. No se muestra al usuario.
    let detail: String
}

private struct FinalText {
    var text: String
    var confidence: Double?
}

// MARK: - Plugin

final class LocalSpeechPlugin: Plugin {
    private let service = SpeechService()

    /// Estado del dictado para un idioma. No muestra ningún diálogo de permisos.
    @objc public func status(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(LocaleArgs.self)
        let service = self.service
        Task { @MainActor in
            invoke.resolve(await service.status(locale: args.locale))
        }
    }

    /// Pide al sistema que descargue el modelo del idioma y devuelve el estado posterior.
    @objc public func prepareModel(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(LocaleArgs.self)
        let service = self.service
        Task { @MainActor in
            invoke.resolve(await service.prepareModel(locale: args.locale))
        }
    }

    /// Pide los permisos que falten, abre el micrófono y empieza a transcribir.
    @objc public func startCapture(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(StartCaptureArgs.self)
        let service = self.service
        Task { @MainActor in
            do {
                let engine = try await service.startCapture(
                    locale: args.locale, captureId: args.captureId, channel: args.channel)
                invoke.resolve(["engine": engine])
            } catch let error as CaptureError {
                logFailure("startCapture: \(error.code.rawValue): \(error.detail)")
                invoke.reject(error.detail, code: error.code.rawValue)
            } catch {
                logFailure("startCapture: \(error)")
                invoke.reject("\(error)", code: FailureCode.engineFailure.rawValue)
            }
        }
    }

    /// Arranca otra sesión de reconocimiento con la misma captura, cuando el sistema cerró la anterior.
    @objc public func continueRecognition(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(ContinueRecognitionArgs.self)
        let service = self.service
        Task { @MainActor in
            await service.continueRecognition(captureId: args.captureId)
            invoke.resolve()
        }
    }

    /// Cierra el reconocimiento y suelta el micrófono. Con `finalize`, espera como mucho
    /// `finalTextWait` el texto definitivo del audio ya recibido y lo devuelve en `finalText`.
    /// Siempre responde.
    @objc public func stopCapture(_ invoke: Invoke) throws {
        let args = try invoke.parseArgs(StopCaptureArgs.self)
        let service = self.service
        Task { @MainActor in
            var result: JsonObject = [:]
            if let final = await service.stopCapture(finalize: args.finalize) {
                result["finalText"] = final.text
                if let confidence = final.confidence {
                    result["confidence"] = confidence
                }
            }
            invoke.resolve(result)
        }
    }
}

@_cdecl("init_plugin_local_speech")
func initPlugin() -> Plugin {
    return LocalSpeechPlugin()
}

// MARK: - Permisos

private enum PermissionState {
    case granted
    case denied
    case undetermined
}

private func microphonePermission() -> PermissionState {
    if #available(iOS 17.0, *) {
        switch AVAudioApplication.shared.recordPermission {
        case .granted: return .granted
        case .denied: return .denied
        case .undetermined: return .undetermined
        @unknown default: return .undetermined
        }
    } else {
        switch AVAudioSession.sharedInstance().recordPermission {
        case .granted: return .granted
        case .denied: return .denied
        case .undetermined: return .undetermined
        @unknown default: return .undetermined
        }
    }
}

private func requestMicrophonePermission() async -> Bool {
    await withCheckedContinuation { continuation in
        if #available(iOS 17.0, *) {
            AVAudioApplication.requestRecordPermission { granted in
                continuation.resume(returning: granted)
            }
        } else {
            AVAudioSession.sharedInstance().requestRecordPermission { granted in
                continuation.resume(returning: granted)
            }
        }
    }
}

/// Permiso de reconocimiento de voz. Solo hace falta para `SFSpeechRecognizer`.
private func speechPermission() -> PermissionState {
    switch SFSpeechRecognizer.authorizationStatus() {
    case .authorized: return .granted
    case .denied, .restricted: return .denied
    case .notDetermined: return .undetermined
    @unknown default: return .undetermined
    }
}

private func requestSpeechPermission() async -> Bool {
    await withCheckedContinuation { continuation in
        SFSpeechRecognizer.requestAuthorization { status in
            continuation.resume(returning: status == .authorized)
        }
    }
}

/// iOS cierra la app si se pide un permiso sin su texto de uso en Info.plist.
private func hasUsageDescription(_ key: String) -> Bool {
    guard let text = Bundle.main.object(forInfoDictionaryKey: key) as? String else {
        return false
    }
    return !text.isEmpty
}

// MARK: - Elección de motor

private enum AnalyzerModuleKind {
    case speechTranscriber
    case dictationTranscriber
}

/// Motor de transcripción elegido para un idioma.
private enum EngineChoice {
    /// iOS 26 o posterior. `installed` es `false` si falta descargar el modelo del idioma.
    case speechAnalyzer(AnalyzerModuleKind, Locale, installed: Bool)
    case sfOnDevice(Locale)

    var kind: String {
        switch self {
        case .speechAnalyzer: return engineSpeechAnalyzer
        case .sfOnDevice: return engineSFOnDevice
        }
    }

    var locale: Locale {
        switch self {
        case .speechAnalyzer(_, let locale, _): return locale
        case .sfOnDevice(let locale): return locale
        }
    }

    var ready: Bool {
        switch self {
        case .speechAnalyzer(_, _, let installed): return installed
        case .sfOnDevice: return true
        }
    }

    /// `SpeechAnalyzer` solo necesita el permiso de micrófono. `SFSpeechRecognizer` necesita
    /// además el de reconocimiento de voz.
    var needsSpeechPermission: Bool {
        switch self {
        case .speechAnalyzer: return false
        case .sfOnDevice: return true
        }
    }

    var permissionDenied: Bool {
        microphonePermission() == .denied || (needsSpeechPermission && speechPermission() == .denied)
    }

    var permissionUndetermined: Bool {
        microphonePermission() == .undetermined
            || (needsSpeechPermission && speechPermission() == .undetermined)
    }
}

private func languageTag(_ locale: Locale) -> String {
    if #available(iOS 16.0, *) {
        return locale.identifier(.bcp47)
    }
    return locale.identifier.replacingOccurrences(of: "_", with: "-")
}

/// Idiomas que se prueban, en orden: el pedido y, para el español, `es-ES`.
private func candidateLocales(_ requested: String) -> [Locale] {
    let trimmed = requested.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "_", with: "-")
    let tag = trimmed.isEmpty ? "es-ES" : trimmed
    let lowered = tag.lowercased()
    let spanish = lowered == "es" || lowered.hasPrefix("es-")
    if spanish && lowered != "es-es" {
        return [Locale(identifier: tag), Locale(identifier: "es-ES")]
    }
    return [Locale(identifier: tag)]
}

/// `SFSpeechRecognizer` que transcribe en el dispositivo, o `nil` si no puede para ese idioma.
private func onDeviceRecognizer(_ locale: Locale) -> SFSpeechRecognizer? {
    guard let recognizer = SFSpeechRecognizer(locale: locale),
        recognizer.supportsOnDeviceRecognition,
        recognizer.isAvailable
    else {
        return nil
    }
    return recognizer
}

/// Elige el motor para un idioma. Prefiere uno que ya pueda transcribir; si ninguno puede, devuelve
/// el de `SpeechAnalyzer` cuyo modelo se puede descargar.
@MainActor
private func resolveEngine(_ requested: String) async -> EngineChoice? {
    let candidates = candidateLocales(requested)
    var downloadable: EngineChoice?
    if #available(iOS 26.0, *) {
        let analyzer = await analyzerChoice(candidates)
        if let ready = analyzer.ready {
            return ready
        }
        downloadable = analyzer.downloadable
    }
    for locale in candidates {
        if let recognizer = onDeviceRecognizer(locale) {
            return .sfOnDevice(recognizer.locale)
        }
    }
    return downloadable
}

private func statusObject(requested: String, engine: EngineChoice?) -> JsonObject {
    guard let engine else {
        return ["availability": "unsupported", "locale": requested, "onDevice": false]
    }
    // Mismo orden que en Rust: denegado > falta el modelo > falta pedir permiso > disponible.
    let availability: String
    if engine.permissionDenied {
        availability = "permission_denied"
    } else if !engine.ready {
        availability = "model_download_required"
    } else if engine.permissionUndetermined {
        availability = "permission_required"
    } else {
        availability = "available"
    }
    return [
        "availability": availability,
        "locale": languageTag(engine.locale),
        "engine": engine.kind,
        "onDevice": true,
    ]
}

// MARK: - Servicio

/// Estado del plugin. Todo se ejecuta en el hilo principal.
@MainActor
private final class SpeechService {
    private var capture: SpeechCapture?

    nonisolated init() {}

    func status(locale: String) async -> JsonObject {
        statusObject(requested: locale, engine: await resolveEngine(locale))
    }

    func prepareModel(locale: String) async -> JsonObject {
        if #available(iOS 26.0, *),
            case .speechAnalyzer(let kind, let engineLocale, installed: false) = await resolveEngine(locale)
        {
            await downloadAnalyzerModel(kind, locale: engineLocale)
        }
        // Antes de iOS 26 no hay forma de pedir la descarga: el usuario instala el idioma de
        // dictado en los ajustes del teclado.
        return await status(locale: locale)
    }

    func startCapture(locale: String, captureId: UInt64, channel: Channel) async throws -> String {
        // Mismo orden que en Rust: sin motor > permiso denegado > falta el modelo > pedir permiso.
        guard let engine = await resolveEngine(locale) else {
            throw CaptureError(code: .unsupported, detail: "no hay transcripción local para \(locale)")
        }
        if engine.permissionDenied {
            // Cada permiso lleva su código para que el aviso nombre el que falta.
            let code: FailureCode =
                microphonePermission() == .denied ? .permissionDenied : .speechPermissionDenied
            throw CaptureError(code: code, detail: "permiso denegado")
        }
        guard engine.ready else {
            throw CaptureError(
                code: .modelMissing, detail: "falta descargar el modelo de \(languageTag(engine.locale))")
        }
        try await requestPermissions(for: engine)

        if let previous = capture {
            capture = nil
            _ = await previous.stop(finalize: false)
        }

        let recognition = try makeRecognition(engine)
        let next = SpeechCapture(id: captureId, channel: channel, recognition: recognition) {
            [weak self] closed in
            if self?.capture === closed {
                self?.capture = nil
            }
        }
        try await next.start()
        capture = next
        return engine.kind
    }

    func continueRecognition(captureId: UInt64) async {
        // Si la captura ya se cerró, Rust lo sabrá por la señal `interrupted` o `failure` que se
        // envió antes de cerrarla. Aquí no hay nada que hacer.
        guard let capture, capture.id == captureId else {
            return
        }
        await capture.continueRecognition()
    }

    func stopCapture(finalize: Bool) async -> FinalText? {
        guard let current = capture else {
            return nil
        }
        capture = nil
        return await current.stop(finalize: finalize)
    }

    private func requestPermissions(for engine: EngineChoice) async throws {
        if microphonePermission() == .undetermined {
            guard hasUsageDescription("NSMicrophoneUsageDescription") else {
                throw CaptureError(
                    code: .engineFailure, detail: "falta NSMicrophoneUsageDescription en Info.plist")
            }
            _ = await requestMicrophonePermission()
        }
        guard microphonePermission() == .granted else {
            throw CaptureError(code: .permissionDenied, detail: "permiso de micrófono denegado")
        }
        guard engine.needsSpeechPermission else {
            return
        }
        if speechPermission() == .undetermined {
            guard hasUsageDescription("NSSpeechRecognitionUsageDescription") else {
                throw CaptureError(
                    code: .engineFailure,
                    detail: "falta NSSpeechRecognitionUsageDescription en Info.plist")
            }
            _ = await requestSpeechPermission()
        }
        guard speechPermission() == .granted else {
            throw CaptureError(
                code: .speechPermissionDenied, detail: "permiso de reconocimiento de voz denegado")
        }
    }

    private func makeRecognition(_ engine: EngineChoice) throws -> RecognitionEngine {
        switch engine {
        case .speechAnalyzer(let kind, let locale, _):
            if #available(iOS 26.0, *) {
                return SpeechAnalyzerEngine(kind: kind, locale: locale)
            }
            throw CaptureError(code: .unsupported, detail: "SpeechAnalyzer necesita iOS 26")
        case .sfOnDevice(let locale):
            return try SFOnDeviceEngine(locale: locale)
        }
    }
}

// MARK: - Captura

/// Lo que un motor comunica mientras transcribe.
@MainActor
private protocol RecognitionHandler: AnyObject {
    /// Texto provisional del segmento en curso. Sustituye al provisional anterior.
    func recognized(partial text: String)
    /// Texto que el motor ya no va a cambiar.
    func recognized(final text: String, confidence: Double?)
    /// El sistema cerró la sesión de reconocimiento sin que nadie lo pidiera.
    func recognitionRunEnded()
}

@MainActor
private protocol RecognitionEngine: AnyObject {
    var handler: RecognitionHandler? { get set }

    /// Arranca una sesión de reconocimiento y deja en `sink` el destino de los búferes del micrófono.
    func startRun(inputFormat: AVAudioFormat, sink: AudioSink) async throws

    /// Termina la sesión de reconocimiento. Con `finalize`, el motor procesa el audio que ya tiene
    /// y entrega por `handler` los textos definitivos antes de volver.
    func endRun(finalize: Bool) async
}

/// Micrófono abierto con un motor concreto. Envía a Rust, por el canal, lo que el motor reconoce:
/// `partial`, `final`, `level`, `run_ended`, `interrupted` y `failure`, siempre con `captureId`.
@MainActor
private final class SpeechCapture: RecognitionHandler {
    let id: UInt64
    private let channel: Channel
    private let recognition: RecognitionEngine
    private let onClosed: (SpeechCapture) -> Void
    private let microphone = MicrophoneInput()
    private let sink = AudioSink()
    private var observers: [NSObjectProtocol] = []
    private var inputFormat: AVAudioFormat?
    private var closed = false
    /// Texto definitivo que llega mientras `stopCapture` espera. Viaja en su respuesta, no por el canal.
    private var stopping: FinalText?
    private var collectingFinalText = false

    init(
        id: UInt64, channel: Channel, recognition: RecognitionEngine,
        onClosed: @escaping (SpeechCapture) -> Void
    ) {
        self.id = id
        self.channel = channel
        self.recognition = recognition
        self.onClosed = onClosed
    }

    func start() async throws {
        recognition.handler = self
        do {
            let format = try microphone.prepare(sink: sink) { [weak self] level in
                DispatchQueue.main.async { [weak self] in
                    self?.send("level", ["level": Double(level)])
                }
            }
            inputFormat = format
            try await recognition.startRun(inputFormat: format, sink: sink)
            try microphone.start()
        } catch {
            closed = true
            microphone.stop()
            sink.set(nil)
            await recognition.endRun(finalize: false)
            recognition.handler = nil
            if let error = error as? CaptureError {
                throw error
            }
            throw CaptureError(code: .engineFailure, detail: "\(error)")
        }
        observeInterruptions()
    }

    func continueRecognition() async {
        guard !closed, let inputFormat else {
            return
        }
        do {
            try await recognition.startRun(inputFormat: inputFormat, sink: sink)
        } catch {
            fail(.engineFailure, detail: "\(error)")
        }
    }

    /// Suelta el micrófono y cierra el motor. Con `finalize`, devuelve el texto definitivo que el
    /// motor entregue en `finalTextWait` y que no se había enviado antes como `final`.
    func stop(finalize: Bool) async -> FinalText? {
        guard !closed else {
            return nil
        }
        closed = true
        removeObservers()
        microphone.stop()
        sink.set(nil)
        if finalize {
            collectingFinalText = true
            let recognition = self.recognition
            await waitUntilDone(orTimeout: finalTextWait) {
                await recognition.endRun(finalize: true)
            }
            collectingFinalText = false
        }
        await recognition.endRun(finalize: false)
        recognition.handler = nil
        return stopping
    }

    // MARK: RecognitionHandler

    func recognized(partial text: String) {
        send("partial", ["text": text])
    }

    func recognized(final text: String, confidence: Double?) {
        if collectingFinalText {
            let previous = stopping?.text ?? ""
            stopping = FinalText(
                text: previous.isEmpty ? text : previous + " " + text, confidence: confidence)
            return
        }
        var fields: JsonObject = ["text": text]
        if let confidence, confidence.isFinite, confidence >= 0, confidence <= 1 {
            fields["confidence"] = confidence
        }
        send("final", fields)
    }

    func recognitionRunEnded() {
        send("run_ended")
    }

    // MARK: Señales y cierre

    private func send(_ type: String, _ fields: JsonObject = [:]) {
        guard !closed else {
            return
        }
        var message: JsonObject = ["captureId": id, "type": type]
        for (key, value) in fields {
            message[key] = value
        }
        channel.send(message)
    }

    /// Una llamada u otra causa externa cortó el audio. Se avisa a Rust y se suelta el micrófono.
    private func interrupt() {
        guard !closed else {
            return
        }
        send("interrupted")
        closeNow()
    }

    /// El motor no puede seguir. `detail` va solo al registro.
    private func fail(_ code: FailureCode, detail: String) {
        guard !closed else {
            return
        }
        logFailure("captura \(id): \(code.rawValue): \(detail)")
        send("failure", ["code": code.rawValue])
        closeNow()
    }

    private func closeNow() {
        closed = true
        removeObservers()
        microphone.stop()
        sink.set(nil)
        let recognition = self.recognition
        Task { @MainActor in
            await recognition.endRun(finalize: false)
            recognition.handler = nil
        }
        onClosed(self)
    }

    private func observeInterruptions() {
        let center = NotificationCenter.default
        // Una llamada, una alarma u otra app que se queda con el audio.
        observers.append(
            center.addObserver(
                forName: AVAudioSession.interruptionNotification, object: nil, queue: .main
            ) { [weak self] notification in
                let raw = notification.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt
                guard raw == AVAudioSession.InterruptionType.began.rawValue else {
                    return
                }
                DispatchQueue.main.async { [weak self] in self?.interrupt() }
            })
        // La app deja de verse: no se sigue escuchando en segundo plano.
        observers.append(
            center.addObserver(
                forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main
            ) { [weak self] _ in
                DispatchQueue.main.async { [weak self] in self?.interrupt() }
            })
        // Cambia la entrada de audio (por ejemplo, se conectan unos auriculares). El sistema para
        // el motor de audio antes de avisar; si sigue en marcha, el aviso es anterior al arranque.
        observers.append(
            center.addObserver(
                forName: .AVAudioEngineConfigurationChange, object: microphone.engine, queue: .main
            ) { [weak self] _ in
                DispatchQueue.main.async { [weak self] in self?.audioConfigurationChanged() }
            })
        observers.append(
            center.addObserver(
                forName: AVAudioSession.mediaServicesWereResetNotification, object: nil, queue: .main
            ) { [weak self] _ in
                DispatchQueue.main.async { [weak self] in
                    self?.fail(.engineFailure, detail: "los servicios de audio se reiniciaron")
                }
            })
    }

    private func audioConfigurationChanged() {
        if !microphone.engine.isRunning {
            interrupt()
        }
    }

    private func removeObservers() {
        for observer in observers {
            NotificationCenter.default.removeObserver(observer)
        }
        observers.removeAll()
    }
}

/// Espera a que `operation` termine o a que pasen `seconds`, lo que ocurra antes.
@MainActor
private func waitUntilDone(
    orTimeout seconds: TimeInterval, _ operation: @escaping @MainActor () async -> Void
) async {
    let gate = Gate()
    await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
        gate.continuation = continuation
        Task { @MainActor in
            await operation()
            gate.open()
        }
        Task { @MainActor in
            try? await Task.sleep(nanoseconds: UInt64(seconds * 1_000_000_000))
            gate.open()
        }
    }
}

@MainActor
private final class Gate {
    var continuation: CheckedContinuation<Void, Never>?

    func open() {
        continuation?.resume()
        continuation = nil
    }
}

// MARK: - Micrófono

/// Destino de los búferes del micrófono. El micrófono escribe desde su hilo de audio y el motor
/// cambia el destino desde el hilo principal.
private final class AudioSink: @unchecked Sendable {
    private let lock = NSLock()
    private var handler: ((AVAudioPCMBuffer) -> Void)?

    func set(_ handler: ((AVAudioPCMBuffer) -> Void)?) {
        lock.lock()
        self.handler = handler
        lock.unlock()
    }

    func push(_ buffer: AVAudioPCMBuffer) {
        lock.lock()
        let handler = self.handler
        lock.unlock()
        handler?(buffer)
    }
}

/// Momento del último aviso de nivel. Solo lo toca el hilo de audio.
private final class LevelClock: @unchecked Sendable {
    var lastAt: TimeInterval = 0
}

/// Entrada del micrófono con `AVAudioEngine`. Los búferes van al motor de transcripción y no se
/// guardan ni se copian a ningún otro sitio.
private final class MicrophoneInput {
    let engine = AVAudioEngine()
    private var tapInstalled = false
    private var sessionActive = false

    /// Activa la sesión de audio e instala la toma del micrófono. Devuelve el formato de los búferes.
    func prepare(sink: AudioSink, onLevel: @escaping @Sendable (Float) -> Void) throws -> AVAudioFormat {
        let session = AVAudioSession.sharedInstance()
        try session.setCategory(.record, mode: .measurement, options: .duckOthers)
        try session.setActive(true, options: .notifyOthersOnDeactivation)
        sessionActive = true

        let input = engine.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else {
            throw CaptureError(code: .engineFailure, detail: "el micrófono no tiene un formato de audio válido")
        }
        let clock = LevelClock()
        input.installTap(onBus: 0, bufferSize: 2048, format: format) { buffer, _ in
            sink.push(buffer)
            let now = ProcessInfo.processInfo.systemUptime
            if now - clock.lastAt >= levelInterval {
                clock.lastAt = now
                onLevel(soundLevel(of: buffer))
            }
        }
        tapInstalled = true
        engine.prepare()
        return format
    }

    func start() throws {
        try engine.start()
    }

    func stop() {
        if tapInstalled {
            engine.inputNode.removeTap(onBus: 0)
            tapInstalled = false
        }
        if engine.isRunning {
            engine.stop()
        }
        if sessionActive {
            sessionActive = false
            try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        }
    }
}

/// Nivel de sonido de un búfer entre 0 y 1. De -50 dB hacia abajo es 0 y de -10 dB hacia arriba es 1.
private func soundLevel(of buffer: AVAudioPCMBuffer) -> Float {
    guard let channels = buffer.floatChannelData, buffer.frameLength > 0 else {
        return 0
    }
    let samples = UnsafeBufferPointer(start: channels[0], count: Int(buffer.frameLength))
    var sum: Float = 0
    for sample in samples {
        sum += sample * sample
    }
    let rms = (sum / Float(buffer.frameLength)).squareRoot()
    guard rms.isFinite, rms > 0 else {
        return 0
    }
    let decibels = 20 * log10(rms)
    return min(max((decibels + 50) / 40, 0), 1)
}

// MARK: - SFSpeechRecognizer en el dispositivo

/// Confianza media de los segmentos de una transcripción, o `nil` si el motor no la da.
private func averageConfidence(_ transcription: SFTranscription) -> Double? {
    let values = transcription.segments.map { Double($0.confidence) }.filter { $0 > 0 }
    guard !values.isEmpty else {
        return nil
    }
    return values.reduce(0, +) / Double(values.count)
}

@MainActor
private final class SFOnDeviceEngine: RecognitionEngine {
    weak var handler: RecognitionHandler?
    private let recognizer: SFSpeechRecognizer
    private var request: SFSpeechAudioBufferRecognitionRequest?
    private var task: SFSpeechRecognitionTask?
    private var runToken = 0
    private var ending = false
    private var endWaiter: CheckedContinuation<Void, Never>?

    init(locale: Locale) throws {
        guard let recognizer = onDeviceRecognizer(locale) else {
            throw CaptureError(
                code: .unsupported, detail: "SFSpeechRecognizer no transcribe en el dispositivo para \(locale.identifier)")
        }
        self.recognizer = recognizer
    }

    func startRun(inputFormat: AVAudioFormat, sink: AudioSink) async throws {
        guard recognizer.supportsOnDeviceRecognition, recognizer.isAvailable else {
            throw CaptureError(code: .unsupported, detail: "el reconocimiento en el dispositivo ya no está disponible")
        }
        runToken += 1
        let token = runToken
        ending = false

        let request = SFSpeechAudioBufferRecognitionRequest()
        // Impide que el sistema envíe el audio por la red. Solo se llega aquí si
        // `supportsOnDeviceRecognition` es `true`.
        request.requiresOnDeviceRecognition = true
        request.shouldReportPartialResults = true
        request.taskHint = .dictation
        if #available(iOS 16.0, *) {
            request.addsPunctuation = false
        }
        self.request = request
        sink.set { buffer in
            request.append(buffer)
        }
        task = recognizer.recognitionTask(with: request) { [weak self] result, error in
            let text = result?.bestTranscription.formattedString
            let isFinal = result?.isFinal ?? false
            let confidence = result.flatMap { averageConfidence($0.bestTranscription) }
            let failure = error.map { "\($0)" }
            DispatchQueue.main.async { [weak self] in
                self?.handle(
                    token: token, text: text, isFinal: isFinal, confidence: confidence, failure: failure)
            }
        }
    }

    private func handle(token: Int, text: String?, isFinal: Bool, confidence: Double?, failure: String?) {
        guard token == runToken else {
            return
        }
        let trimmed = text?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
        if !trimmed.isEmpty {
            if isFinal {
                handler?.recognized(final: trimmed, confidence: confidence)
            } else {
                handler?.recognized(partial: trimmed)
            }
        }
        guard isFinal || failure != nil else {
            return
        }
        // La tarea de reconocimiento ha terminado: con un resultado final o con un error, que es
        // como el sistema avisa de que nadie ha hablado.
        if let failure, !ending {
            logFailure("SFSpeechRecognizer cerró la sesión: \(failure)")
        }
        request = nil
        task = nil
        if ending {
            resumeEndWaiter()
        } else {
            handler?.recognitionRunEnded()
        }
    }

    func endRun(finalize: Bool) async {
        ending = true
        guard let task, let request else {
            resumeEndWaiter()
            return
        }
        if finalize {
            // El reconocedor procesa el audio recibido y responde con el resultado final.
            request.endAudio()
            task.finish()
            await withCheckedContinuation { (continuation: CheckedContinuation<Void, Never>) in
                resumeEndWaiter()
                endWaiter = continuation
            }
        } else {
            task.cancel()
            self.task = nil
            self.request = nil
            runToken += 1
            resumeEndWaiter()
        }
    }

    private func resumeEndWaiter() {
        endWaiter?.resume()
        endWaiter = nil
    }
}

// MARK: - SpeechAnalyzer (iOS 26 o posterior)

@available(iOS 26.0, *)
private enum AnalyzerTranscriber {
    case speech(SpeechTranscriber)
    case dictation(DictationTranscriber)

    /// Resultados provisionales para mostrar el texto mientras se habla y confianza por tramo.
    /// No se pide puntuación automática a `DictationTranscriber`.
    static func make(_ kind: AnalyzerModuleKind, locale: Locale) -> AnalyzerTranscriber {
        switch kind {
        case .speechTranscriber:
            return .speech(
                SpeechTranscriber(
                    locale: locale,
                    transcriptionOptions: [],
                    reportingOptions: [.volatileResults, .fastResults],
                    attributeOptions: [.transcriptionConfidence]))
        case .dictationTranscriber:
            return .dictation(
                DictationTranscriber(
                    locale: locale,
                    contentHints: [],
                    transcriptionOptions: [],
                    reportingOptions: [.volatileResults, .frequentFinalization],
                    attributeOptions: [.transcriptionConfidence]))
        }
    }

    var module: any SpeechModule {
        switch self {
        case .speech(let transcriber): return transcriber
        case .dictation(let transcriber): return transcriber
        }
    }

    @MainActor
    func forEachResult(_ body: @MainActor (AttributedString, Bool) -> Void) async throws {
        switch self {
        case .speech(let transcriber):
            for try await result in transcriber.results {
                body(result.text, result.isFinal)
            }
        case .dictation(let transcriber):
            for try await result in transcriber.results {
                body(result.text, result.isFinal)
            }
        }
    }
}

/// Motores de `SpeechAnalyzer` para los idiomas candidatos: el que ya tiene el modelo instalado y,
/// si no hay ninguno, el que puede descargarlo.
@available(iOS 26.0, *)
@MainActor
private func analyzerChoice(_ candidates: [Locale]) async -> (ready: EngineChoice?, downloadable: EngineChoice?) {
    var downloadable: EngineChoice?

    func consider(_ kind: AnalyzerModuleKind, _ locale: Locale) async -> EngineChoice? {
        let module = AnalyzerTranscriber.make(kind, locale: locale).module
        switch await AssetInventory.status(forModules: [module]) {
        case .installed:
            return .speechAnalyzer(kind, locale, installed: true)
        case .supported, .downloading:
            if downloadable == nil {
                downloadable = .speechAnalyzer(kind, locale, installed: false)
            }
            return nil
        case .unsupported:
            return nil
        @unknown default:
            return nil
        }
    }

    if SpeechTranscriber.isAvailable {
        for candidate in candidates {
            if let locale = await SpeechTranscriber.supportedLocale(equivalentTo: candidate),
                let ready = await consider(.speechTranscriber, locale)
            {
                return (ready, nil)
            }
        }
    }
    for candidate in candidates {
        if let locale = await DictationTranscriber.supportedLocale(equivalentTo: candidate),
            let ready = await consider(.dictationTranscriber, locale)
        {
            return (ready, nil)
        }
    }
    return (nil, downloadable)
}

/// Pide al sistema el modelo del idioma. Apple lo descarga de sus servidores; el audio no interviene.
@available(iOS 26.0, *)
@MainActor
private func downloadAnalyzerModel(_ kind: AnalyzerModuleKind, locale: Locale) async {
    let module = AnalyzerTranscriber.make(kind, locale: locale).module
    do {
        guard let request = try await AssetInventory.assetInstallationRequest(supporting: [module])
        else {
            return
        }
        await waitUntilDone(orTimeout: downloadWait) {
            do {
                try await request.downloadAndInstall()
            } catch {
                logFailure("no se pudo descargar el modelo de voz: \(error)")
            }
        }
    } catch {
        logFailure("no se pudo pedir el modelo de voz: \(error)")
    }
}

/// Confianza media de los tramos de un resultado, o `nil` si el motor no la da.
@available(iOS 26.0, *)
private func averageConfidence(_ text: AttributedString) -> Double? {
    var total = 0.0
    var count = 0
    for run in text.runs {
        if let confidence = run[AttributeScopes.SpeechAttributes.ConfidenceAttribute.self] {
            total += confidence
            count += 1
        }
    }
    return count > 0 ? total / Double(count) : nil
}

/// Convierte los búferes del micrófono al formato que pide el analizador. Solo se usa desde el
/// hilo de audio.
private final class BufferConverter: @unchecked Sendable {
    private let converter: AVAudioConverter?
    private let output: AVAudioFormat

    init?(from input: AVAudioFormat, to output: AVAudioFormat) {
        self.output = output
        if input == output {
            converter = nil
        } else {
            guard let converter = AVAudioConverter(from: input, to: output) else {
                return nil
            }
            self.converter = converter
        }
    }

    func convert(_ buffer: AVAudioPCMBuffer) -> AVAudioPCMBuffer? {
        guard let converter else {
            return buffer
        }
        let ratio = output.sampleRate / buffer.format.sampleRate
        let capacity = AVAudioFrameCount((Double(buffer.frameLength) * ratio).rounded(.up)) + 32
        guard let converted = AVAudioPCMBuffer(pcmFormat: output, frameCapacity: capacity) else {
            return nil
        }
        var consumed = false
        var failure: NSError?
        let status = converter.convert(to: converted, error: &failure) { _, inputStatus in
            if consumed {
                inputStatus.pointee = .noDataNow
                return nil
            }
            consumed = true
            inputStatus.pointee = .haveData
            return buffer
        }
        guard status != .error, failure == nil, converted.frameLength > 0 else {
            return nil
        }
        return converted
    }
}

@available(iOS 26.0, *)
@MainActor
private final class SpeechAnalyzerEngine: RecognitionEngine {
    weak var handler: RecognitionHandler?
    private let kind: AnalyzerModuleKind
    private let locale: Locale
    private var analyzer: SpeechAnalyzer?
    private var input: AsyncStream<AnalyzerInput>.Continuation?
    private var results: Task<Void, Never>?
    private var runToken = 0
    private var ending = false

    init(kind: AnalyzerModuleKind, locale: Locale) {
        self.kind = kind
        self.locale = locale
    }

    func startRun(inputFormat: AVAudioFormat, sink: AudioSink) async throws {
        runToken += 1
        let token = runToken
        ending = false

        let transcriber = AnalyzerTranscriber.make(kind, locale: locale)
        // Devuelve `nil` cuando falta el modelo del idioma.
        guard
            let format = await SpeechAnalyzer.bestAvailableAudioFormat(
                compatibleWith: [transcriber.module], considering: inputFormat)
        else {
            throw CaptureError(code: .modelMissing, detail: "falta el modelo de \(locale.identifier)")
        }
        guard let converter = BufferConverter(from: inputFormat, to: format) else {
            throw CaptureError(code: .engineFailure, detail: "no se puede convertir el audio del micrófono")
        }

        let analyzer = SpeechAnalyzer(modules: [transcriber.module])
        let (stream, continuation) = AsyncStream.makeStream(of: AnalyzerInput.self)
        self.analyzer = analyzer
        self.input = continuation
        results = Task { @MainActor [weak self] in
            var failure: String?
            do {
                try await transcriber.forEachResult { text, isFinal in
                    self?.deliver(token: token, text: text, isFinal: isFinal)
                }
            } catch {
                failure = "\(error)"
            }
            self?.resultsEnded(token: token, failure: failure)
        }
        try await analyzer.start(inputSequence: stream)
        sink.set { buffer in
            if let converted = converter.convert(buffer) {
                continuation.yield(AnalyzerInput(buffer: converted))
            }
        }
    }

    private func deliver(token: Int, text: AttributedString, isFinal: Bool) {
        guard token == runToken else {
            return
        }
        let plain = String(text.characters).trimmingCharacters(in: .whitespacesAndNewlines)
        guard !plain.isEmpty else {
            return
        }
        // Un resultado provisional sustituye al anterior; uno final cierra ese tramo de audio.
        if isFinal {
            handler?.recognized(final: plain, confidence: averageConfidence(text))
        } else {
            handler?.recognized(partial: plain)
        }
    }

    private func resultsEnded(token: Int, failure: String?) {
        guard token == runToken, !ending else {
            return
        }
        if let failure {
            logFailure("SpeechAnalyzer cerró la sesión: \(failure)")
        }
        analyzer = nil
        input?.finish()
        input = nil
        handler?.recognitionRunEnded()
    }

    func endRun(finalize: Bool) async {
        ending = true
        input?.finish()
        input = nil
        guard let analyzer else {
            return
        }
        let results = self.results
        if finalize {
            do {
                // Procesa el audio recibido hasta el final de la entrada y cierra la sesión.
                try await analyzer.finalizeAndFinishThroughEndOfInput()
            } catch {
                await analyzer.cancelAndFinishNow()
            }
            // Cuando la secuencia de resultados termina, los textos definitivos ya se han entregado.
            await results?.value
        } else {
            // También corta una llamada anterior con `finalize` que siga esperando.
            await analyzer.cancelAndFinishNow()
            results?.cancel()
        }
        if self.analyzer === analyzer {
            self.analyzer = nil
            self.results = nil
        }
    }
}
