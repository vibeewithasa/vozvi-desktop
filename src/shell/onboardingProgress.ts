export const ONBOARDING_STORAGE_KEY = "vozvi.ui.onboarding";

export type OnboardingStep = 2 | 3;
export type OnboardingProgress = OnboardingStep | "complete";

export function loadOnboardingProgress(): OnboardingProgress {
  try {
    const progress = window.localStorage.getItem(ONBOARDING_STORAGE_KEY);
    if (progress === "complete") return "complete";
    if (progress === "3") return 3;
  } catch {
    // If storage is unavailable, offer setup again.
  }
  return 2;
}

export function saveOnboardingProgress(progress: OnboardingProgress): void {
  try {
    window.localStorage.setItem(ONBOARDING_STORAGE_KEY, String(progress));
  } catch {
    // The current session can still continue.
  }
}
