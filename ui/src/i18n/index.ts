import en from "./en";
import ptBR from "./pt-BR";

export type Locale = "en" | "pt-BR";

const translations: Record<Locale, Record<string, string>> = {
  en,
  "pt-BR": ptBR,
};

let currentLocale: Locale = "en";
let listeners: Array<() => void> = [];

export function setLocale(locale: Locale) {
  if (currentLocale !== locale) {
    currentLocale = locale;
    // Notify listeners of locale change
    listeners.forEach((fn) => fn());
  }
}

export function getLocale(): Locale {
  return currentLocale;
}

/**
 * Translate a key, with optional positional interpolation.
 * Placeholders like {0}, {1} are replaced with the corresponding args.
 */
export function t(key: string, ...args: (string | number)[]): string {
  let str =
    translations[currentLocale][key] || translations["en"][key] || key;
  for (let i = 0; i < args.length; i++) {
    str = str.replace(`{${i}}`, String(args[i]));
  }
  return str;
}

/**
 * Subscribe to locale changes. Returns an unsubscribe function.
 */
export function onLocaleChange(fn: () => void): () => void {
  listeners.push(fn);
  return () => {
    listeners = listeners.filter((l) => l !== fn);
  };
}
