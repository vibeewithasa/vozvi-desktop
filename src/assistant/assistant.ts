import { invoke } from "@tauri-apps/api/core";
import { useEffect, useRef, useState } from "react";
import type { CaptureState } from "../audio/capture";
import type { Locale, MessageKey } from "../i18n/translations";

export const profileFields = ["about", "experience", "technologies", "projects", "education", "certifications", "skills", "achievements", "resume", "additional"] as const;
export const jobFields = ["title", "company", "description", "requirements", "responsibilities", "technologies", "companyInfo", "notes"] as const;

type Profile = Record<(typeof profileFields)[number], string>;
type Job = Record<(typeof jobFields)[number], string>;
const emptyFields = <K extends string>(fields: readonly K[]) =>
  Object.fromEntries(fields.map((field) => [field, ""])) as Record<K, string>;
export const emptyProfile = emptyFields(profileFields);
export const emptyJob = emptyFields(jobFields);
export const answerStyles = ["natural", "concise", "keyPoints", "technical", "star", "custom"] as const;
export const answerLengths = ["short", "medium", "long"] as const;
export const endpointingModes = ["fast", "balanced", "accurate"] as const;
export const sensitivityLevels = ["low", "normal", "high"] as const;
export const intentModes = ["strict", "balanced", "flexible"] as const;
export const INSTRUCTIONS_BYTES = 4096;

export type Settings = {
  provider?: "api" | "chatgpt";
  speechLanguage: Locale;
  modelPath: string;
  glossary: string;
  contextVocabulary: boolean;
  endpointing: (typeof endpointingModes)[number];
  voiceModel: boolean;
  accelerator: "auto" | "cpu";
  sensitivity: (typeof sensitivityLevels)[number];
  intentMode: (typeof intentModes)[number];
  autoSend: boolean;
  endpoint: string;
  model: string;
  answerLanguage: Locale | "auto";
  answerStyle: (typeof answerStyles)[number];
  answerLength: (typeof answerLengths)[number];
  shareProfile: boolean;
  profile: Profile;
  shareJob: boolean;
  job: Job;
  custom: { enabled: boolean; text: string };
};
export type SpeechEngine = {
  models: { name: string; path: string; bytes: number }[];
  voiceModel: boolean;
  acceleratedBuild: "cuda" | "vulkan" | null;
  active: { model: string; backend: "cpu" | "cuda" | "vulkan"; voiceModel: boolean } | null;
};
export const readSpeechEngine = () => invoke<SpeechEngine>("speech_engine");
export type SettingsView = { settings: Settings; credentialConfigured: boolean };
export type ChatGptStatus = "disconnected" | "identityOnly" | "authorized" | "notEligible" | "expired" | "revoked";
export type ChatGptView = {
  accounts: { key: string; email: string | null; status: ChatGptStatus }[];
  active: string | null;
  pendingRegistration: boolean;
  signingIn: boolean;
  models: { slug: string; displayName: string }[];
  model: string | null;
  notice: string | null;
  welcome: boolean;
  quotaBlocked: boolean;
  diagnostic: Diagnostic | null;
  /** Only set by the reply to a connection check. */
  checkReply: string | null;
};
/** What happened to the last ChatGPT request. No tokens, prompts or answers. */
export type Diagnostic = {
  outcome: string; status: number | null; requestId: string | null; model: string | null; contentType: string | null;
  shape: string | null; code: string | null; kind: string | null; param: string | null;
  events: string[]; textDeltas: number; durationMs: number;
};
export type ChatGptAction =
  | { action: "view" | "check" | "connect" | "reconnect" | "enablePlan" | "cancel" | "signOut" | "refreshModels" | "manageUsage" | "acknowledgePlan" | "discardPending" }
  | { action: "select"; key: string }
  | { action: "selectModel"; model: string };
export const chatGptAccount = (action: ChatGptAction) => action.action === "check"
  ? invoke<ChatGptView>("chatgpt_check")
  : invoke<ChatGptView>("chatgpt_account", { action });
export const selectedChatGpt = (view: ChatGptView | null) => view?.accounts.find((account) => account.key === view.active);
export const chatGptStatus: Record<ChatGptStatus, MessageKey> = {
  disconnected: "chatDisconnected",
  identityOnly: "chatPermission",
  authorized: "chatAuthorized",
  notEligible: "chatNotEligible",
  expired: "chatExpired",
  revoked: "chatRevoked",
};
export const providerReady = (settings: Settings | null, chat: ChatGptView | null) => settings?.provider === "chatgpt"
  ? selectedChatGpt(chat)?.status === "authorized" && !chat?.quotaBlocked && chat?.models.some((model) => model.slug === chat.model)
  : Boolean(settings?.endpoint && settings.model);
export type IntentKind = "direct_question" | "implicit_request" | "instruction" | "follow_up" | "self_directed" | "rhetorical" |
  "thinking_aloud" | "filler" | "acknowledgment" | "statement" | "ambiguous" | "invalid";
export type IntentReason = "explicitQuestion" | "request" | "indirectRequest" | "followUp" | "byContext" | "needsContext" |
  "selfDirected" | "resolved" | "rhetorical" | "thinking" | "filler" | "acknowledgment" | "announcement" | "statement" |
  "incomplete" | "noSpeech" | "joined";
/** What the application decided about one finished intervention; the text to send is `request`. */
export type Intent = {
  kind: IntentKind; decision: "respond" | "wait" | "ignore"; reason: IntentReason; score: number;
  request?: string; joined?: boolean; supersededBy?: number;
  /** Words set aside as introduction; the transcript itself is untouched. */
  setAside?: string; answerLanguage?: "en" | "es"; questions?: number;
};
export type Transcript = { id: number; segment: number; text: string; original: string; latencyMs: number; intent: Intent };

export const intentKindLabels: Record<IntentKind, MessageKey> = {
  direct_question: "kindDirectQuestion", implicit_request: "kindImplicitRequest", instruction: "kindInstruction",
  follow_up: "kindFollowUp", self_directed: "kindSelfDirected", rhetorical: "kindRhetorical",
  thinking_aloud: "kindThinkingAloud", filler: "kindFiller", acknowledgment: "kindAcknowledgment",
  statement: "kindStatement", ambiguous: "kindAmbiguous", invalid: "kindInvalid",
};
export const intentReasonLabels: Record<IntentReason, MessageKey> = {
  explicitQuestion: "reasonExplicitQuestion", request: "reasonRequest", indirectRequest: "reasonIndirectRequest",
  followUp: "reasonFollowUp", byContext: "reasonByContext", needsContext: "reasonNeedsContext",
  selfDirected: "reasonSelfDirected", resolved: "reasonResolved", rhetorical: "reasonRhetorical",
  thinking: "reasonThinking", filler: "reasonFiller", acknowledgment: "reasonAcknowledgment",
  announcement: "reasonAnnouncement", statement: "reasonStatement", incomplete: "reasonIncomplete",
  noSpeech: "reasonNoSpeech", joined: "reasonJoined",
};
export const intentDecisionLabels: Record<Intent["decision"], MessageKey> = {
  respond: "intentRespond", wait: "intentWait", ignore: "intentIgnore",
};
export type Answer = {
  requestId: number;
  sessionId: number | null;
  questionId: string;
  question: string;
  text: string;
  running: boolean;
  error: string | null;
  firstTokenMs: number | null;
  durationMs: number | null;
  canRevise: boolean;
};
/** One question and its answer, as the application keeps them for the whole session. */
export type Exchange = Answer & {
  id: number;
  /** Position in the conversation, starting at 1. */
  number: number;
  askedAtMs: number;
  /** The intervention as cleaned up, and exactly as recognized. */
  heard: string | null;
  original: string | null;
  revision: number;
  variation: Variation | null;
  /** Why the last revision did not replace the answer; the earlier answer was kept. */
  revisionError: string | null;
  provider: "api" | "chatgpt";
  model: string;
};
export type Conversation = { sessionId: number | null; epoch: number; ended: boolean; exchanges: Exchange[] };
/** What the application sends: only the exchanges that changed since the reader's last view. */
type ConversationDelta = {
  sessionId: number | null; epoch: number; rev: number; ended: boolean; total: number; changed: Exchange[];
};
type Known = { epoch: number; rev: number; exchanges: Exchange[] };
export const noConversation: Conversation = { sessionId: null, epoch: 0, ended: false, exchanges: [] };

/** Applies a delta to what the reader already has. Null `complete` means ask for everything again. */
export function mergeConversation(known: Known | null, delta: ConversationDelta): { known: Known | null; conversation: Conversation } {
  const base = known && known.epoch === delta.epoch ? known.exchanges : [];
  let exchanges = base;
  if (delta.changed.length) {
    const byId = new Map(base.map((exchange) => [exchange.id, exchange]));
    for (const exchange of delta.changed) byId.set(exchange.id, exchange);
    exchanges = [...byId.values()];
  }
  const conversation = { sessionId: delta.sessionId, epoch: delta.epoch, ended: delta.ended, exchanges };
  return { known: exchanges.length === delta.total ? { epoch: delta.epoch, rev: delta.rev, exchanges } : null, conversation };
}

export const latestExchange = (conversation: Conversation) => conversation.exchanges[conversation.exchanges.length - 1] ?? null;
export type Snapshot = {
  capture: CaptureState;
  segment: number | null;
  transcript: {
    sessionId: number | null;
    /** Finished interventions. */
    segments: Transcript[];
    /** The intervention still being heard; never sent automatically. */
    pending: { text: string; waiting: boolean } | null;
    error: string | null;
  };
  conversation: Conversation;
  testAnswer: Answer | null;
  memoryCount: number;
};

export type Variation = "regenerate" | "shorter" | "expand";
export type Question = {
  id: string; text: string; sessionId?: number; segment?: number; includeContext?: boolean;
  /** The intervention as cleaned up and as recognized, kept with the answer for review. */
  heard?: string; original?: string;
};
export type PromptMessage = { role: "system" | "user"; content: string };
export type CategoryReport = {
  shared: boolean;
  typedLimit: number;
  typedBytes: number;
  typedShortened: string[];
  documentLimit: number;
  documentBytes: number;
  documents: { name: string; enabled: boolean; usedFragments: number; totalFragments: number; sections: string[] }[];
};
export type PromptPreviewData = { messages: PromptMessage[]; context: { profile: CategoryReport; job: CategoryReport } };
export const makeAnswer = (question: Question) => invoke<number>("generate_answer", { question });
export const readPromptPreview = (question: Question) => invoke<PromptPreviewData>("preview_prompt", { question });
export const readPrompt = (question: Question) => readPromptPreview(question).then((preview) => preview.messages);
export const reviseAnswer = (exchangeId: number, requestId: number, variation: Variation) =>
  invoke<number>("revise_answer", { exchangeId, requestId, variation });
export const discardConversation = (epoch: number) => invoke<void>("discard_conversation", { epoch });
export const cancelAnswer = (requestId: number) => invoke<void>("cancel_answer", { requestId });

export const readSettings = () => invoke<SettingsView>("local_settings");
export type StoreHealth = { damaged: boolean; backup: boolean };
export type StorageHealth = { settings: StoreHealth; documents: StoreHealth };
export const storageHealth = () => invoke<StorageHealth>("storage_health");
/** Repairs one unreadable file at the user's request; the unreadable bytes are kept beside it. */
export const storageRecover = (store: "settings" | "documents", action: "restore" | "reset") =>
  invoke<StorageHealth>("storage_recover", { store, action });
export const saveSettings = (settings: Settings, credential: string, forget: boolean) =>
  invoke<SettingsView>("save_local_settings", { settings, credential: credential.trim() || null, forget });

export function useSnapshot(active: boolean) {
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [disconnected, setDisconnected] = useState(false);
  // Each window keeps its own view; the application sends only what changed since then.
  const known = useRef<Known | null>(null);
  useEffect(() => {
    let alive = true;
    let timer: ReturnType<typeof setTimeout> | undefined;
    const refresh = async () => {
      try {
        const { conversation: delta, ...rest } = await invoke<Omit<Snapshot, "conversation"> & { conversation: ConversationDelta }>(
          "assistant_snapshot", { epoch: known.current?.epoch, since: known.current?.rev });
        if (alive) {
          const merged = mergeConversation(known.current, delta);
          known.current = merged.known;
          setSnapshot({ ...rest, conversation: merged.conversation });
          setDisconnected(false);
        }
      } catch {
        if (alive) setDisconnected(true);
      }
      if (alive && active) timer = setTimeout(() => void refresh(), 150);
    };
    void refresh();
    return () => {
      alive = false;
      clearTimeout(timer);
    };
  }, [active]);
  return { snapshot, disconnected };
}

// Whisper often drops accents and question marks. Unaccented "como" needs a verb: "como protegerías", not "como equipo".
const promptStart = /^(?:(?:please\s+)?(?:tell me|talk me through|explain|describe|walk me through|give me an example|share an example|compare|could you|can you|would you|i(?:'d| would) like (?:you )?to|(?:how|why) (?:do|does|did|would|can|is|are)|what (?:is|are|do|does|would))\b|(?:por favor,?\s+)?(?:cu[eé]ntame|cu[eé]nteme|cu[eé]ntanos|expl[ií]queme|descr[ií]bame|expl[ií]came|explica|describe|descr[ií]beme|dame un ejemplo|compara|podr[ií]as|puedes|h[aá]blame|h[aá]blanos|dime|plat[ií]came|menciona|enumera|me gustar[ií]a|quisiera|cómo|como (?:te |lo |se )?\p{L}{3,}(?:as|r[ií]a)|qu[eé] (?:es|son|har[ií]as|ventajas|diferencia)|cu[aá]l(?:es)?|por qu[eé])(?![\p{L}]))/iu;

export function questionsIn(text: string): string[] {
  return text
    .trim()
    .split(/(?<=[.!?])\s+(?=[¿¡\p{Lu}])/u)
    .map((sentence) => sentence.trim().replace(/(\?)[.]+$/u, "$1"))
    .filter((sentence) => sentence.length >= 5 && (sentence.endsWith("?") || promptStart.test(sentence)));
}

// Words that can make up a lead-in ("Perfecto, voy contigo. Primera pregunta: ...") and nothing else.
const leadWords = new Set(("perfecto vale ok okay bien muy entendido claro listo de acuerdo gracias voy contigo adelante " +
  "empecemos comencemos sigamos vamos ver aqui ahi va otra siguiente la el solo pregunta primera segunda tercera " +
  "ultima nueva great alright sure got it understood thanks thank you here's heres next one another just the question " +
  "first second third last let's lets go ahead ready i'm im with you").split(" "));
const plainWords = (text: string) => text.toLocaleLowerCase().normalize("NFD").replace(/\p{M}/gu, "")
  .replace(/[^\p{L}\p{N}' ]+/gu, " ").split(/\s+/u).filter(Boolean);

/**
 * The part of a transcript to answer. Leading clauses made only of lead-in words are left out;
 * anything with other content stays, because it may be context. Null when nothing asks anything.
 */
export function extractQuestion(text: string): string | null {
  if (!questionsIn(text).length) return null;
  let rest = text.trim();
  let lead = rest;
  for (;;) {
    const clause = /^([^.!?:;,¿¡]+)[.!?:;,]+\s*(\S.*)$/su.exec(lead);
    const words = clause ? plainWords(clause[1]) : [];
    if (!clause || !words.length || !words.every((word) => leadWords.has(word))) break;
    lead = clause[2];
  }
  // Only a lead-in that is followed by the question itself is dropped.
  if (lead.startsWith("¿") || questionsIn(lead.split(/(?<=[.!?])\s+/u)[0]).length) rest = lead;
  return rest.replace(/\?\.+$/u, "?");
}

export const questionKey = (text: string) =>
  text.toLocaleLowerCase().normalize("NFKC").replace(/[^\p{L}\p{N}]+/gu, " ").trim();

const errors: Record<string, MessageKey> = {
  settings: "localSettingsError",
  contextLimit: "localContextLimit",
  staleAnswer: "localStaleAnswer",
  incomplete: "localIncomplete",
  endpoint: "localEndpointError",
  provider: "localProviderError",
  credential: "localCredentialError",
  quota: "localQuotaError",
  network: "localNetworkError",
  timeout: "localTimeoutError",
  response: "localResponseError",
  question: "localQuestionError",
  cancelled: "localCancelled",
  window: "localWindowError",
  chatgptAdmission: "chatAdmission",
  chatgptBrowser: "chatBrowserError",
  chatgptBusy: "chatBusy",
  chatgptCallback: "chatCallbackError",
  chatgptCapability: "chatCapabilityError",
  chatgptConsentDenied: "chatConsentDenied",
  chatgptDisconnected: "chatDisconnected",
  chatgptEmpty: "chatEmptyAnswer",
  chatgptExpired: "chatExpired",
  chatgptIdentity: "chatIdentityError",
  chatgptInterrupted: "chatInterrupted",
  chatgptLoginTimeout: "chatLoginTimeout",
  chatgptModel: "chatModelUnavailable",
  chatgptNotEligible: "chatNotEligible",
  chatgptPermission: "chatPermission",
  chatgptRegistration: "chatRegistrationError",
  chatgptRevocationUnconfirmed: "chatRevocationUnconfirmed",
  chatgptRevoked: "chatRevoked",
  chatgptRestricted: "chatRestricted",
  chatgptRoute: "chatRouteError",
  chatgptService: "chatServiceError",
  chatgptSignOutStorage: "chatSignOutStorage",
  chatgptSignOutUnconfirmed: "chatSignOutUnconfirmed",
  chatgptUnavailable: "chatUnavailable",
  chatgptVaultBusy: "chatVaultBusy",
  documents: "docStorage",
  historyFull: "chatHistoryFull",
  generationBusy: "chatBusyGenerating",
};
/** What a failed answer asks of the person, so the message can say what to do rather than what broke. */
export type FailureKind = "connection" | "timeout" | "quota" | "access" | "incomplete" | "other";
const failureKinds: Record<string, FailureKind> = {
  network: "connection", chatgptService: "connection", chatgptRoute: "connection",
  timeout: "timeout",
  quota: "quota",
  credential: "access", provider: "access", endpoint: "access", chatgptDisconnected: "access", chatgptExpired: "access",
  chatgptRevoked: "access", chatgptNotEligible: "access", chatgptPermission: "access", chatgptRestricted: "access",
  chatgptModel: "access", chatgptUnavailable: "access",
  incomplete: "incomplete", response: "incomplete", chatgptEmpty: "incomplete", chatgptInterrupted: "incomplete",
};
export const failureKind = (code: string): FailureKind => failureKinds[code] ?? "other";

export const localError = (error: unknown): MessageKey =>
  typeof error === "string" && Object.prototype.hasOwnProperty.call(errors, error) ? errors[error] : "localUnexpected";
