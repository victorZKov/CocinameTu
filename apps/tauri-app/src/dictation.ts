import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import type {
  Dictation,
  DictationAvailability,
  DictationListener,
  DictationSession,
} from '@recetario/ui-shared';

const LOCALE = 'es-ES';

interface SpeechStatus {
  availability: DictationAvailability;
}

/** Abre el micrófono con el plugin `local-speech`. Los avisos de otras sesiones se descartan. */
async function openSession(listener: DictationListener): Promise<DictationSession> {
  const sessionId = crypto.randomUUID();
  let stopListening: UnlistenFn[] = [];
  const close = (): void => {
    stopListening.forEach((stop) => stop());
    stopListening = [];
  };
  const on = async <T>(name: string, handle: (payload: T) => void): Promise<void> => {
    stopListening.push(
      await listen<T & { session_id: string }>(`local-speech://${name}`, ({ payload }) => {
        if (payload.session_id === sessionId) handle(payload);
      }),
    );
  };
  const begin = (): Promise<void> =>
    invoke<void>('plugin:local-speech|start', {
      request: { locale: LOCALE, session_id: sessionId },
    });

  try {
    await Promise.all([
      on<{ text: string }>('partial', ({ text }) => listener.onPartial(text)),
      on<{ text: string; confidence: number | null }>('final-segment', ({ text, confidence }) =>
        listener.onFinal(text, confidence),
      ),
      on<{ level: number }>('level', ({ level }) => listener.onLevel(level)),
      on<{ message: string }>('error', ({ message }) => listener.onError(message)),
      on<{ state: 'listening' | 'paused' | 'stopped'; reason?: 'silence' }>(
        'state',
        ({ state, reason }) => {
          if (state === 'stopped') close();
          listener.onState(state, reason);
        },
      ),
    ]);
    await begin();
  } catch (err) {
    close();
    throw err;
  }

  return {
    resume: begin,
    stop: () => invoke<void>('plugin:local-speech|stop', { session_id: sessionId }),
    cancel: () => {
      close();
      return invoke<void>('plugin:local-speech|cancel', { session_id: sessionId });
    },
  };
}

export function createDictation(): Dictation {
  const availability = async (command: 'status' | 'prepare_model'): Promise<DictationAvailability> =>
    (await invoke<SpeechStatus>(`plugin:local-speech|${command}`, { locale: LOCALE })).availability;
  return {
    status: () => availability('status'),
    prepare: () => availability('prepare_model'),
    listen: openSession,
    tidy: (section, text) => invoke('cmd_tidy_dictation', { section, text }),
    arrange: (text) => invoke('cmd_arrange_dictation', { text }),
    marks: (fields, servingsSaid) => invoke('cmd_dictation_marks', { fields, servingsSaid }),
    draft: () => invoke('cmd_dictation_draft'),
    keep: async (section, text, confidence) => {
      await invoke<null>('cmd_keep_dictation', { section, text, confidence });
    },
    clear: async (section) => {
      await invoke<null>('cmd_clear_dictation', { section });
    },
    save: (fields) => invoke('cmd_save_dictated_recipe', { fields }),
  };
}
