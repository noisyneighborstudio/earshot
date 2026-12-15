"""Create time-aligned 22 kHz WAV fixtures for the macOS conversation test."""
import argparse
import subprocess
import tempfile
import wave
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("--cycles", type=int, choices=[1, 3], default=1)
cycles = parser.parse_args().cycles
rate = 22050
target = Path(".exact")
target.mkdir(exist_ok=True)
tracks = {"mic": bytearray(), "call": bytearray()}

def silence(duration):
    return bytes(int(rate * duration) * 2)

def speak(track, text, gap=0.35):
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp) / "turn.wav"
        subprocess.run(["say", "-v", "Samantha" if track == "call" else "Daniel",
                        "--file-format=WAVE", "--data-format=LEI16@22050", "-o", path, text], check=True)
        with wave.open(str(path)) as f:
            audio = f.readframes(f.getnframes())
        for role, samples in tracks.items():
            samples.extend(silence(gap))
            samples.extend(audio if role == track else bytes(len(audio)))

speak("call", "Where would you like to go on our weekend trip?", 0.7)
speak("mic", "I would like to go to Baltimore to see the harbor.")
speak("call", "What will you pack in the blue backpack?")
speak("mic", "I will bring pizza, definitely pizza.")
speak("call", "When should we meet at the station?")
speak("mic", "Meet me at the entrance near the clock tower.")
for role, samples in tracks.items():
    with wave.open(str(target / ("turn-" + role + ".wav")), "wb") as f:
        f.setparams((1, 2, rate, 0, "NONE", "not compressed"))
        f.writeframes(samples * cycles)
