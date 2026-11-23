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
    "The selected device is no longer available. Using the system default.",
  communicationsDefaultOption: "Windows communications default",
  communicationsDefaultCurrent: "currently {name}",
  communicationsDefaultNone: "no communications device available",
  meetingAppHint:
    "Meeting apps do not always use the Windows communications default. Select the output your meeting app actually plays through.",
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
    "El dispositivo seleccionado ya no está disponible. Se usa el predeterminado del sistema.",
  communicationsDefaultOption: "Predeterminado de comunicaciones de Windows",
  communicationsDefaultCurrent: "actualmente {name}",
  communicationsDefaultNone: "no hay dispositivo de comunicaciones disponible",
  meetingAppHint:
    "Las aplicaciones de reuniones no siempre usan el dispositivo de comunicaciones predeterminado de Windows. Selecciona la salida por la que reproduce tu aplicación de reuniones.",
};

export const MESSAGES: Record<Locale, Messages> = { en, es };