// Aviso sonoro cuando acaba el tiempo de un paso. El móvil solo deja sonar si el audio se preparó
// al tocar la pantalla, así que `prepareAlarm` se llama al poner en marcha el reloj.

let audio: AudioContext | null = null;
let repeat: ReturnType<typeof setInterval> | null = null;

export function prepareAlarm(): void {
  audio ??= new AudioContext();
  void audio.resume();
}

function beep(): void {
  navigator.vibrate?.([400, 200, 400]);
  if (!audio) return;
  for (const delay of [0, 0.35, 0.7]) {
    const tone = audio.createOscillator();
    const volume = audio.createGain();
    const start = audio.currentTime + delay;
    tone.frequency.value = 880;
    volume.gain.setValueAtTime(0.5, start);
    volume.gain.exponentialRampToValueAtTime(0.001, start + 0.28);
    tone.connect(volume).connect(audio.destination);
    tone.start(start);
    tone.stop(start + 0.3);
  }
}

/** Suena cada dos segundos hasta que alguien lo para, un minuto como mucho. */
export function startAlarm(onStop: () => void): void {
  stopAlarm();
  let times = 0;
  beep();
  repeat = setInterval(() => {
    times += 1;
    if (times >= 30) {
      stopAlarm();
      onStop();
    } else {
      beep();
    }
  }, 2000);
}

export function stopAlarm(): void {
  if (repeat !== null) clearInterval(repeat);
  repeat = null;
  navigator.vibrate?.(0);
}
