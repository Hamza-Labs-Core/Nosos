// SPDX-License-Identifier: MPL-2.0
// Never use the default server-backed recognition request.
import Foundation
import Speech
import AVFoundation

guard #available(macOS 10.15, *),
      let language = ProcessInfo.processInfo.environment["NOSOS_LANGUAGE"],
      let recognizer = SFSpeechRecognizer(locale: Locale(identifier: language)),
      recognizer.supportsOnDeviceRecognition else { exit(1) }
let request = SFSpeechAudioBufferRecognitionRequest()
request.requiresOnDeviceRecognition = true
request.shouldReportPartialResults = false
let audio = AVAudioEngine()
var listening: SFSpeechRecognitionTask?
SFSpeechRecognizer.requestAuthorization { status in
    guard status == .authorized else { exit(1) }
    AVCaptureDevice.requestAccess(for: .audio) { allowed in
        guard allowed else { exit(1) }
        let input = audio.inputNode
        let format = input.outputFormat(forBus: 0)
        guard format.sampleRate > 0, format.channelCount > 0 else { exit(1) }
        listening = recognizer.recognitionTask(with: request) { result, error in
            if let result = result, result.isFinal {
                print(result.bestTranscription.formattedString)
                fflush(stdout)
                exit(0)
            }
            if error != nil { exit(1) }
        }
        input.installTap(onBus: 0, bufferSize: 1024, format: format) { buffer, _ in
            request.append(buffer)
        }
        do { try audio.start() } catch { exit(1) }
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) {
            audio.stop()
            request.endAudio()
        }
    }
}
RunLoop.main.run(until: Date(timeIntervalSinceNow: 25))
