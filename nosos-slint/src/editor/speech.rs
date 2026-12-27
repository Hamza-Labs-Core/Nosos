// SPDX-License-Identifier: MPL-2.0
//! Desktop-only local speech. Content goes through an anonymous pipe, never
//! into a shell command, temporary file, network service or trace record.
use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{
        mpsc::{self, Receiver, TryRecvError},
        Mutex,
    },
};

const UNAVAILABLE:&str="No compatible offline recognizer or microphone is available for this language. No audio was sent off this device.\nلا يتوفر ميكروفون أو محرك إملاء يعمل دون اتصال لهذه اللغة. لم يُرسل أي صوت خارج الجهاز.";
const NO_VOICE: &str =
    "Install a local speech voice for this language.\nثبّت صوت قراءة محليًا لهذه اللغة.";
trait Backend {
    fn speak(&mut self, word: &str, voice: &str, speed: i32) -> bool;
    fn dictate(&mut self, arabic: bool) -> Option<String>;
}
fn words(text: &str) -> impl Iterator<Item = (Range<usize>, bool)> + '_ {
    // Unicode words may contain two scripts with no intervening space.
    nosos_text::word_ranges(text).flat_map(move |range| {
        let mut pieces = Vec::new();
        let mut from = range.start;
        let mut script = None;
        for (at, c) in text[range.clone()]
            .char_indices()
            .filter(|(_, c)| c.is_alphabetic())
        {
            let ar =
                matches!(c,'\u{600}'..='\u{8ff}'|'\u{fb50}'..='\u{fdff}'|'\u{fe70}'..='\u{feff}');
            if let Some(previous) = script.replace(ar) {
                if previous != ar {
                    pieces.push((from..range.start + at, previous));
                    from = range.start + at;
                }
            }
        }
        pieces.push((from..range.end, script.unwrap_or(false)));
        pieces
    })
}
fn speak(
    backend: &mut impl Backend,
    word: &str,
    arabic: bool,
    voices: &[String; 2],
    speed: i32,
) -> bool {
    let voice = &voices[usize::from(arabic)];
    let voice = if voice.is_empty() {
        if arabic {
            "ar"
        } else {
            "en"
        }
    } else {
        voice
    };
    backend.speak(word, voice, speed.clamp(-5, 5))
}

#[derive(Default, Clone)]
struct Process(Arc<Mutex<Option<Child>>>);
impl Process {
    fn stop(&self) {
        if let Some(mut child) = self.0.lock().unwrap().take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
    fn start(
        &self,
        cmd: &mut Command,
        stop: &AtomicBool,
    ) -> Option<(
        std::process::ChildStdin,
        BufReader<std::process::ChildStdout>,
    )> {
        let mut current = self.0.lock().ok()?;
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let pipes = (child.stdin.take()?, BufReader::new(child.stdout.take()?));
        *current = Some(child);
        Some(pipes)
    }
    fn finished(&self) -> bool {
        loop {
            {
                let mut guard = self.0.lock().unwrap();
                let Some(child) = guard.as_mut() else {
                    return false;
                };
                match child.try_wait() {
                    Ok(None) => {}
                    Ok(Some(status)) => {
                        guard.take();
                        return status.success();
                    }
                    Err(_) => return false,
                }
            }
            std::thread::sleep(Duration::from_millis(12));
        }
    }
}
struct Native {
    process: Process,
    stop: Arc<AtomicBool>,
    #[cfg(windows)]
    sapi: Option<(
        std::process::ChildStdin,
        BufReader<std::process::ChildStdout>,
    )>,
}
impl Drop for Native {
    fn drop(&mut self) {
        self.process.stop();
    }
}
#[cfg(windows)]
fn powershell(script: &str) -> Command {
    use std::os::windows::process::CommandExt;
    let mut cmd = Command::new("powershell.exe");
    cmd.creation_flags(0x08000000)
        .args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}
#[cfg(windows)]
impl Backend for Native {
    fn speak(&mut self, word: &str, voice: &str, speed: i32) -> bool {
        const SAY: &str = r#"$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Speech
[Console]::InputEncoding=[Text.UTF8Encoding]::new($false)
$s=[System.Speech.Synthesis.SpeechSynthesizer]::new()
$voices=$s.GetInstalledVoices() | Where-Object Enabled | ForEach-Object VoiceInfo
while($null -ne ($request=[Console]::ReadLine())){
 $v,$rate,$text=$request.Split([char]9)
 $name=$voices | Where-Object { $_.Name -eq $v -or $_.Culture.TwoLetterISOLanguageName -eq $v } | Select-Object -First 1
 if(!$name){exit 1}
 $s.SelectVoice($name.Name)
 $s.Rate=[int]$rate
 $s.Speak($text)
 [Console]::WriteLine('done')
}"#;
        if self.sapi.is_none() {
            self.sapi = self.process.start(&mut powershell(SAY), &self.stop);
        }
        let Some((input, output)) = &mut self.sapi else {
            return false;
        };
        let mut line = String::new();
        !voice.contains(['\t', '\r', '\n'])
            && writeln!(input, "{voice}\t{speed}\t{word}").is_ok()
            && output.read_line(&mut line).is_ok()
            && line.trim() == "done"
    }
    fn dictate(&mut self, arabic: bool) -> Option<String> {
        // System.Speech uses installed desktop recognizers only. Do not open
        // the microphone at all unless the requested grammar can be loaded.
        let mut cmd = powershell(
            r#"$ErrorActionPreference='Stop'
Add-Type -AssemblyName System.Speech
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
$info=[System.Speech.Recognition.SpeechRecognitionEngine]::InstalledRecognizers() | Where-Object {$_.Culture.TwoLetterISOLanguageName -eq $env:NOSOS_LANGUAGE} | Select-Object -First 1
if(!$info){exit 1}
$r=[System.Speech.Recognition.SpeechRecognitionEngine]::new($info)
try{
 $r.LoadGrammar([System.Speech.Recognition.DictationGrammar]::new())
 $r.SetInputToDefaultAudioDevice()
 $result=$r.Recognize([TimeSpan]::FromSeconds(10))
 if($result){[Console]::WriteLine($result.Text)}
}finally{$r.Dispose()}"#,
        );
        cmd.env("NOSOS_LANGUAGE", if arabic { "ar" } else { "en" });
        let (_, mut output) = self.process.start(&mut cmd, &self.stop)?;
        let mut text = String::new();
        output.read_line(&mut text).ok()?;
        (self.process.finished() && !text.trim().is_empty()).then(|| text.trim().to_owned())
    }
}
#[cfg(not(windows))]
impl Backend for Native {
    fn speak(&mut self, word: &str, voice: &str, speed: i32) -> bool {
        let rate = (170 + speed * 20).to_string();
        let mut commands = Vec::new();
        if cfg!(target_os = "macos") {
            let mut say = Command::new("/usr/bin/say");
            let voice = if matches!(voice, "ar" | "en") {
                let Ok(list) = Command::new("/usr/bin/say").args(["-v", "?"]).output() else {
                    return false;
                };
                let names = String::from_utf8_lossy(&list.stdout);
                let language = format!(" {voice}_");
                let Some(name) = names
                    .lines()
                    .find_map(|line| line.split_once(&language).map(|(name, _)| name.trim()))
                else {
                    return false;
                };
                name.to_owned()
            } else {
                voice.to_owned()
            };
            say.args(["-v", &voice, "-r", &rate]);
            commands.push(say);
        } else {
            for exe in ["espeak-ng", "espeak"] {
                let mut cmd = Command::new(exe);
                cmd.args(["-v", voice, "-s", &rate, "--stdin"]);
                commands.push(cmd);
            }
            let mut spd = Command::new("spd-say");
            spd.args([
                "--wait",
                "--pipe-mode",
                "--rate",
                &(speed * 15).to_string(),
                if matches!(voice, "ar" | "en") {
                    "--language"
                } else {
                    "--synthesis-voice"
                },
                voice,
            ]);
            commands.push(spd);
        }
        for mut cmd in commands {
            if let Some((mut stdin, _)) = self.process.start(&mut cmd, &self.stop) {
                let ok = writeln!(stdin, "{word}").is_ok();
                drop(stdin);
                if self.process.finished() && ok {
                    return true;
                }
            }
        }
        false
    }
    fn dictate(&mut self, arabic: bool) -> Option<String> {
        // Only opt into a recognizer whose entire audio path is local.
        #[cfg(target_os = "macos")]
        let mut cmd = {
            let mut cmd = Command::new("/usr/bin/swift");
            cmd.args(["-e", include_str!("offline.swift")])
                .env("NOSOS_LANGUAGE", if arabic { "ar-SA" } else { "en-US" });
            cmd
        };
        #[cfg(not(target_os = "macos"))]
        let mut cmd = {
            if arabic {
                return None;
            }
            let mut cmd = Command::new("pocketsphinx_continuous");
            cmd.args(["-inmic", "yes", "-logfn", "/dev/null"]);
            cmd
        };
        let (_, mut output) = self.process.start(&mut cmd, &self.stop)?;
        let mut text = String::new();
        output.read_line(&mut text).ok()?;
        self.process.stop();
        (!text.trim().is_empty()).then(|| text.trim().to_owned())
    }
}
enum Event {
    Word(usize, Range<usize>),
    Text(String),
    Failed(&'static str),
    Done,
}
#[derive(Default)]
pub(super) struct Session {
    rx: Option<Receiver<Event>>,
    process: Process,
    stop: Arc<AtomicBool>,
    cursor: DocRange,
    revision: u64,
    cell: Option<(usize, usize, usize)>,
}
impl Drop for Session {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.process.stop();
    }
}
impl EditorController {
    pub(super) fn speech_command(&mut self, ui: &EditorWindow, cmd: &str) {
        if cmd == "speech-poll" {
            self.poll_speech(ui);
            return;
        }
        if self.speech.rx.is_some() {
            self.end_speech(ui);
        }
        if cmd == "speech-stop" {
            return;
        }
        let dictate = cmd == "dictate";
        if dictate && (self.view_only.is_some() || self.restricted) {
            ui.set_speech_message(UNAVAILABLE.into());
            ui.set_dialog("speech".into());
            return;
        }
        let start = self.shown().min(self.layout.pages().len());
        let pages = if dictate {
            vec![]
        } else {
            self.layout.pages()[start..]
                .iter()
                .map(|p| p.text.clone())
                .collect::<Vec<_>>()
        };
        let voices = [
            ui.get_english_voice().trim().to_owned(),
            ui.get_arabic_voice().trim().to_owned(),
        ];
        let speed = ui.get_speech_rate();
        let arabic = ui.get_dictate_arabic();
        let (tx, rx) = mpsc::channel();
        self.speech = Session::default();
        self.speech.rx = Some(rx);
        self.speech.cursor = self.cursor.range;
        self.speech.cell = self.cursor.cell;
        self.speech.revision = self.edit.revision();
        let mut backend = Native {
            process: self.speech.process.clone(),
            stop: self.speech.stop.clone(),
            #[cfg(windows)]
            sapi: None,
        };
        ui.set_speech_active(true);
        ui.set_speech_message(SharedString::default());
        tracing::info!(dictate, speed, "starting local speech");
        self.log_feature(if dictate {
            "dictation started"
        } else {
            "read aloud started"
        });
        std::thread::spawn(move || {
            if dictate {
                let _ = tx.send(
                    backend
                        .dictate(arabic)
                        .map_or(Event::Failed(UNAVAILABLE), Event::Text),
                );
                return;
            }
            for (i, page) in pages.iter().enumerate() {
                for (range, ar) in words(page) {
                    if backend.stop.load(Ordering::Acquire)
                        || tx.send(Event::Word(start + i, range.clone())).is_err()
                    {
                        return;
                    }
                    if !speak(&mut backend, &page[range], ar, &voices, speed) {
                        let _ = tx.send(Event::Failed(NO_VOICE));
                        return;
                    }
                }
            }
            let _ = tx.send(Event::Done);
        });
    }
    fn end_speech(&mut self, ui: &EditorWindow) {
        self.speech = Session::default();
        self.viewed = None;
        ui.set_speech_active(false);
        self.log_feature("speech ended");
        self.sync(ui, None);
    }
    fn poll_speech(&mut self, ui: &EditorWindow) {
        let Some(rx) = &self.speech.rx else {
            ui.set_speech_active(false);
            return;
        };
        if self.edit.revision() != self.speech.revision
            || self.cursor.range != self.speech.cursor
            || self.cursor.cell != self.speech.cell
        {
            self.end_speech(ui);
            return;
        }
        match rx.try_recv() {
            Ok(Event::Word(page, range)) => {
                if self
                    .layout
                    .page(page)
                    .is_some_and(|p| p.text.get(range.clone()).is_some())
                {
                    self.viewed = Some((page, range));
                    self.sync(ui, None);
                } else {
                    self.end_speech(ui);
                }
            }
            Ok(Event::Text(text)) => {
                self.end_speech(ui);
                let result =
                    self.transact(|editor| editor.replace_input(editor.cursor.range, &text, false));
                self.sync(ui, result.err());
            }
            Ok(Event::Failed(message)) => {
                self.end_speech(ui);
                self.log_feature("speech unavailable");
                ui.set_speech_message(message.into());
                ui.set_dialog("speech".into());
            }
            Err(TryRecvError::Empty) => {}
            _ => self.end_speech(ui),
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Mock(Vec<(String, String, i32)>);
    impl Backend for Mock {
        fn speak(&mut self, word: &str, voice: &str, speed: i32) -> bool {
            self.0.push((word.into(), voice.into(), speed));
            true
        }
        fn dictate(&mut self, _: bool) -> Option<String> {
            None
        }
    }
    #[test]
    fn local_results_highlight_the_word_and_insert_only_at_the_original_cursor() {
        i_slint_backend_testing::init_no_event_loop();
        let ui = EditorWindow::new().unwrap();
        let mut edit = EditSession::new_blank(false);
        edit.insert_text(DocPos::new(0, 0), "Hello سلام", None, false)
            .unwrap();
        let mut editor = EditorController::new(edit, None).unwrap();
        editor.settings = None;
        let send = |editor: &mut EditorController, event| {
            let (tx, rx) = mpsc::channel();
            editor.speech.rx = Some(rx);
            editor.speech.revision = editor.edit.revision();
            editor.speech.cursor = editor.cursor.range;
            assert!(tx.send(event).is_ok());
            editor.poll_speech(&ui);
        };
        let before = editor.edit.revision();
        send(&mut editor, Event::Word(0, 0..5));
        assert_eq!(editor.viewed, Some((0, 0..5)));
        assert_eq!(editor.edit.revision(), before);
        send(&mut editor, Event::Failed(UNAVAILABLE));
        assert_eq!(ui.get_speech_message(), UNAVAILABLE);
        assert_eq!(editor.edit.revision(), before);
        send(&mut editor, Event::Text("Word ".into()));
        assert!(editor.edit.full_text().contains("Word "));
        let (tx, rx) = mpsc::channel();
        editor.speech.rx = Some(rx);
        editor.speech.revision = editor.edit.revision();
        editor.speech.cursor = DocRange::new(DocPos::new(0, 1), DocPos::new(0, 1));
        assert!(tx.send(Event::Text("late".into())).is_ok());
        editor.poll_speech(&ui);
        assert!(!editor.edit.full_text().contains("late"));
    }
    #[test]
    fn word_boundaries_are_utf8_and_voices_follow_the_script() {
        let text = "Hello، سَلَام world";
        let mut mock = Mock::default();
        let voices = ["en-local".into(), "ar-local".into()];
        for (range, arabic) in words(text) {
            assert!(speak(&mut mock, &text[range], arabic, &voices, 2));
        }
        assert_eq!(mock.0.len(), 3);
        assert_eq!(mock.0[1], ("سَلَام".into(), "ar-local".into(), 2));
        assert_eq!(mock.0[2].1, "en-local");
        assert!(mock.dictate(false).is_none());
        assert!(UNAVAILABLE.contains("offline") && UNAVAILABLE.contains("دون"));
    }
}
