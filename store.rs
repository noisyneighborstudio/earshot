// Included by the upstream macOS worker.
use exact_engine_api::{CallFailure, CallFailureKind, Reply};

pub struct Store(earshot_data::EarshotData);

impl Store {
    pub fn open(library: std::path::PathBuf) -> Result<Self, String> {
        // Keep these frameworks loaded for the bridge's objc_getClass calls.
        std::hint::black_box([
            &raw const AUDIO_ENGINE,
            &raw const CAPTURE_DEVICE,
            &raw const SPEECH_RECOGNIZER,
            &raw const LANGUAGE_RECOGNIZER,
        ]);
        earshot_data::EarshotData::open(library).map(Self)
    }

    pub fn call(&mut self, name: &str, args: &[u8]) -> Reply {
        Reply::Called(
            self.0
                .call(name, args)
                .map_err(|message| CallFailure::new(CallFailureKind::Unavailable, &message)),
        )
    }
}

// The host links the Rust archive with swiftc, which does not inherit Cargo's
// framework flags. Carry them in the Mach-O object, including frameworks whose
// Objective-C classes are looked up by name.
core::arch::global_asm!(
    r#".linker_option "-framework", "CoreAudio"
       .linker_option "-framework", "Carbon"
       .linker_option "-framework", "AVFAudio"
       .linker_option "-framework", "AVFoundation"
       .linker_option "-framework", "Speech"
       .linker_option "-framework", "NaturalLanguage""#
);

unsafe extern "C" {
    #[link_name = "OBJC_CLASS_$_AVAudioEngine"]
    static AUDIO_ENGINE: u8;
    #[link_name = "OBJC_CLASS_$_AVCaptureDevice"]
    static CAPTURE_DEVICE: u8;
    #[link_name = "OBJC_CLASS_$_SFSpeechRecognizer"]
    static SPEECH_RECOGNIZER: u8;
    #[link_name = "OBJC_CLASS_$_NLLanguageRecognizer"]
    static LANGUAGE_RECOGNIZER: u8;
}
