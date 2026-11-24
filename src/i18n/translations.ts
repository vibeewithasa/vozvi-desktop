export const SUPPORTED_LOCALES = ["en", "es"] as const;
export type Locale = (typeof SUPPORTED_LOCALES)[number];

export const DEFAULT_LOCALE: Locale = "en";

/** Native name of each locale, shown in the language controls. */
export const LOCALE_NAMES: Record<Locale, string> = {
  en: "English",
  es: "Español",
};

const en = {
  chooseLanguage: "Choose your language",
  languageGroupLabel: "Interface language",
  loading: "Loading…",
  statusReady: "Application ready: {name} v{version}",
  statusError: "The application could not load its status.",
  audioOutputHeading: "Audio output",
  audioOutputHint:
    "Choose the playback device Vozvi will listen to later. No audio is being captured.",
  systemDefaultOption: "System default",
  systemDefaultCurrent: "currently {name}",
  systemDefaultNone: "no default device available",
  windowsDefaultBadge: "Windows default",
  refreshDevices: "Refresh devices",
  devicesLoading: "Loading audio devices…",
  devicesEmpty:
    "No active audio output devices were found. Connect or enable one, then refresh.",
  devicesError: "Audio devices could not be listed. Try refreshing.",
  selectionUnavailable:
    "The selected output device is not available. It stays selected until you choose another one; reconnect it or pick a different output.",
  communicationsDefaultOption: "Windows communications default",
  communicationsDefaultCurrent: "currently {name}",
  communicationsDefaultNone: "no communications device available",
  meetingAppHint:
    "Meeting apps do not always use the Windows communications default. Select the output your meeting app actually plays through.",
  captureHeading: "Audio capture (diagnostic)",
  captureNotice:
    "Loopback captures the entire output mix of the selected device: the interviewer, music, notifications, videos and any other app sound, and also your own voice if it is routed to that output (for example through monitoring or sidetone). Other sounds can affect later transcription and suggestions, so pause or close unrelated playback while capturing. Audio is processed in memory only, is not saved or sent anywhere, and no speech recognition runs. The microphone is not captured.",
  captureStart: "Start capture",
  captureStop: "Stop capture",
  captureIdle: "Not capturing",
  captureActive: "Capturing the audio output",
  captureFormat: "Format: {rate} Hz, {channels} channels, {format}",
  captureFrames: "Frames captured: {count}",
  captureSilent: "Silent buffers: {count}",
  captureDiscontinuities: "Discontinuities: {count}",
  pipelineRates: "Processing: {input} Hz to {output} Hz mono",
  pipelineQueue: "Queue: {depth} of {capacity} chunks (peak {peak})",
  pipelineDropped: "Dropped chunks: {count}",
  pipelineConsumerActive: "Diagnostic consumer: receiving audio",
  pipelineConsumerWaiting: "Diagnostic consumer: waiting for audio",
  pipelineResets: "Resets after gaps: {count}",
  pipelineProblems: "Processing problems: {count}",
  captureErrorFormat: "This output device uses an audio format Vozvi cannot process yet.",
  captureLevel: "Signal level",
  captureLevelUnavailable: "No audio has arrived since the last update.",
  captureErrorNoDefault: "Windows has no output device for that default.",
  captureErrorEndpoint: "The selected output device is not available.",
  captureErrorAlready: "A capture is already running.",
  captureErrorStart: "Capture could not start. Try another output device.",
  captureErrorFailed: "Capture stopped unexpectedly. Retry, or stop the session.",
  captureErrorShutdown:
    "The previous capture has not released the audio device yet. Wait a moment and try again.",
  captureErrorUnsupported: "Audio capture is only supported on Windows.",
  captureErrorInvalid: "That action is not available in the current capture state.",
  captureErrorInvalidEndpoint: "The selected endpoint is not a valid output device. Choose another output.",
  captureErrorDeviceLost:
    "The output device was lost and capture could not be restored automatically. Retry, or stop the session.",
  captureStateRecovering: "Recovering the audio device…",
  captureRecoveryAttempt: "Recovery attempt {attempt} of {max}",
  captureRecoveryPending: "Preparing the first recovery attempt…",
  captureRecoveryDeviceLost: "Reason: the output device became unavailable.",
  captureRecoveryDefaultChanged: "Reason: the Windows default output changed; following it.",
  captureRecovered: "Capture recovered. Audio before the interruption is not included.",
  captureOutputName: "Capturing from: {name}",
  captureOutputUnnamed: "Capturing from the selected output (its name is not available).",
  captureRetry: "Retry capture",
  sessionRecoveries: "Automatic recoveries: {count}",
  deviceUnavailableOption: "{name} (unavailable)",
  deviceUnknownName: "Unknown device",
  deviceUnnamed: "Unnamed output device",
  captureStatusUnknown:
    "Capture status unknown. Reconnecting to the audio controller… Stop is available in case a capture is still running.",
  capturePause: "Pause capture",
  captureResume: "Resume capture",
  captureStateStarting: "Starting capture…",
  captureStatePausing: "Pausing: releasing the audio device…",
  captureStatePaused: "Capture paused. Vozvi is not collecting audio.",
  captureStateResuming: "Resuming capture…",
  captureStateStopping: "Stopping: releasing the audio device…",
  captureStateError: "Capture needs attention. Retry, or stop the session.",
  captureCleanupPending: "Waiting for the audio device to be released…",
  captureResumeFailed:
    "Resume failed and the session is still paused. Try again, or stop the session to choose another output.",
  sessionInfo: "Session {session}, segment {segment}",
  sessionCounts: "Pauses: {pauses}, resumes: {resumes}",
  sessionDuration: "Active: {active} s, paused: {paused} s",
  sessionFrames: "Frames captured in the session: {count}",
  sessionChunks:
    "Session chunks: {produced} produced, {consumed} consumed, {dropped} dropped (overload), {discarded} discarded at pause or stop",
} as const;

export type MessageKey = keyof typeof en;
export type Messages = Record<MessageKey, string>;

const es: Messages = {
  chooseLanguage: "Elige tu idioma",
  languageGroupLabel: "Idioma de la interfaz",
  loading: "Cargando…",
  statusReady: "Aplicación lista: {name} v{version}",
  statusError: "La aplicación no pudo cargar su estado.",
  audioOutputHeading: "Salida de audio",
  audioOutputHint:
    "Elige el dispositivo de reproducción que Vozvi escuchará más adelante. No se está capturando audio.",
  systemDefaultOption: "Predeterminado del sistema",
  systemDefaultCurrent: "actualmente {name}",
  systemDefaultNone: "no hay dispositivo predeterminado disponible",
  windowsDefaultBadge: "Predeterminado de Windows",
  refreshDevices: "Actualizar dispositivos",
  devicesLoading: "Cargando dispositivos de audio…",
  devicesEmpty:
    "No se encontraron dispositivos de salida de audio activos. Conecta o habilita uno y actualiza.",
  devicesError:
    "No se pudieron listar los dispositivos de audio. Intenta actualizar.",
  selectionUnavailable:
    "El dispositivo de salida seleccionado no está disponible. Sigue seleccionado hasta que elijas otro; vuelve a conectarlo o elige una salida distinta.",
  communicationsDefaultOption: "Predeterminado de comunicaciones de Windows",
  communicationsDefaultCurrent: "actualmente {name}",
  communicationsDefaultNone: "no hay dispositivo de comunicaciones disponible",
  meetingAppHint:
    "Las aplicaciones de reuniones no siempre usan el dispositivo de comunicaciones predeterminado de Windows. Selecciona la salida por la que reproduce tu aplicación de reuniones.",
  captureHeading: "Captura de audio (diagnóstico)",
  captureNotice:
    "La captura loopback registra toda la mezcla de salida del dispositivo seleccionado: el entrevistador, música, notificaciones, videos y cualquier otro sonido de aplicaciones, y también tu propia voz si se enruta a esa salida (por ejemplo mediante monitoreo o sidetone). Otros sonidos pueden afectar la transcripción y las sugerencias posteriores, por lo que debes pausar o cerrar la reproducción ajena mientras capturas. El audio se procesa solo en memoria, no se guarda ni se envía a ningún lugar, y no se ejecuta reconocimiento de voz. El micrófono no se captura.",
  captureStart: "Iniciar captura",
  captureStop: "Detener captura",
  captureIdle: "Sin capturar",
  captureActive: "Capturando la salida de audio",
  captureFormat: "Formato: {rate} Hz, {channels} canales, {format}",
  captureFrames: "Fotogramas capturados: {count}",
  captureSilent: "Búferes silenciosos: {count}",
  captureDiscontinuities: "Discontinuidades: {count}",
  pipelineRates: "Procesamiento: {input} Hz a {output} Hz mono",
  pipelineQueue: "Cola: {depth} de {capacity} fragmentos (máximo {peak})",
  pipelineDropped: "Fragmentos descartados: {count}",
  pipelineConsumerActive: "Consumidor de diagnóstico: recibiendo audio",
  pipelineConsumerWaiting: "Consumidor de diagnóstico: esperando audio",
  pipelineResets: "Reinicios tras interrupciones: {count}",
  pipelineProblems: "Problemas de procesamiento: {count}",
  captureErrorFormat: "Este dispositivo de salida usa un formato de audio que Vozvi aún no puede procesar.",
  captureLevel: "Nivel de señal",
  captureLevelUnavailable: "No ha llegado audio desde la última actualización.",
  captureErrorNoDefault: "Windows no tiene un dispositivo de salida para ese predeterminado.",
  captureErrorEndpoint: "El dispositivo de salida seleccionado no está disponible.",
  captureErrorAlready: "Ya hay una captura en curso.",
  captureErrorStart: "No se pudo iniciar la captura. Prueba con otro dispositivo de salida.",
  captureErrorFailed:
    "La captura se detuvo inesperadamente. Reintenta o detén la sesión.",
  captureErrorShutdown:
    "La captura anterior aún no ha liberado el dispositivo de audio. Espera un momento y vuelve a intentarlo.",
  captureErrorUnsupported: "La captura de audio solo es compatible con Windows.",
  captureErrorInvalid: "Esa acción no está disponible en el estado actual de la captura.",
  captureErrorInvalidEndpoint: "El punto de conexión seleccionado no es un dispositivo de salida válido. Elige otra salida.",
  captureErrorDeviceLost:
    "Se perdió el dispositivo de salida y no se pudo restaurar la captura automáticamente. Reintenta o detén la sesión.",
  captureStateRecovering: "Recuperando el dispositivo de audio…",
  captureRecoveryAttempt: "Intento de recuperación {attempt} de {max}",
  captureRecoveryPending: "Preparando el primer intento de recuperación…",
  captureRecoveryDeviceLost: "Motivo: el dispositivo de salida dejó de estar disponible.",
  captureRecoveryDefaultChanged: "Motivo: cambió la salida predeterminada de Windows; se sigue el cambio.",
  captureRecovered: "Captura recuperada. El audio anterior a la interrupción no se incluye.",
  captureOutputName: "Capturando desde: {name}",
  captureOutputUnnamed: "Capturando desde la salida seleccionada (su nombre no está disponible).",
  captureRetry: "Reintentar captura",
  sessionRecoveries: "Recuperaciones automáticas: {count}",
  deviceUnavailableOption: "{name} (no disponible)",
  deviceUnknownName: "Dispositivo desconocido",
  deviceUnnamed: "Dispositivo de salida sin nombre",
  captureStatusUnknown:
    "Estado de la captura desconocido. Reconectando con el controlador de audio… Detener sigue disponible por si una captura continúa activa.",
  capturePause: "Pausar captura",
  captureResume: "Reanudar captura",
  captureStateStarting: "Iniciando captura…",
  captureStatePausing: "Pausando: liberando el dispositivo de audio…",
  captureStatePaused: "Captura en pausa. Vozvi no está recopilando audio.",
  captureStateResuming: "Reanudando captura…",
  captureStateStopping: "Deteniendo: liberando el dispositivo de audio…",
  captureStateError: "La captura necesita atención. Reintenta o detén la sesión.",
  captureCleanupPending: "Esperando a que se libere el dispositivo de audio…",
  captureResumeFailed:
    "No se pudo reanudar y la sesión sigue en pausa. Inténtalo de nuevo, o detén la sesión para elegir otra salida.",
  sessionInfo: "Sesión {session}, segmento {segment}",
  sessionCounts: "Pausas: {pauses}, reanudaciones: {resumes}",
  sessionDuration: "Activa: {active} s, en pausa: {paused} s",
  sessionFrames: "Fotogramas capturados en la sesión: {count}",
  sessionChunks:
    "Fragmentos de la sesión: {produced} producidos, {consumed} consumidos, {dropped} perdidos (sobrecarga), {discarded} eliminados al pausar o detener",
};

export const MESSAGES: Record<Locale, Messages> = { en, es };