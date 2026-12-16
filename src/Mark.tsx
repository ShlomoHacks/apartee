import { getTheme } from "./i18n";
// Apartee logo, from the brand masters in brand/apartee (copied to public/brand).
// Guidelines: small cut at 32 px and below; reversed versions on dark
// backgrounds; the wordmark is always the outlined file, never typed text.

function Themed({ colour, reversed, alt, className, width, height }: {
  colour: string;
  reversed: string;
  alt: string;
  className?: string;
  width?: number;
  height?: number;
}) {
  return (
    <picture className={className}>
      {/* Reversed logo on dark: the theme can be forced in Settings, so check it, not only macOS. */}
      {getTheme() === "system" && <source srcSet={reversed} media="(prefers-color-scheme: dark)" />}
      <img src={getTheme() === "dark" ? reversed : colour} alt={alt} width={width} height={height} draggable={false} />
    </picture>
  );
}

/** The symbol alone. `size` in px picks the small cut when it is 32 or less. */
export function Mark({ size = 28, className = "mark", alt = "" }: { size?: number; className?: string; alt?: string }) {
  const cut = size <= 32 ? "symbol-small" : "symbol";
  return (
    <Themed
      className={className}
      colour={`/brand/apartee-${cut}-colour.svg`}
      reversed={`/brand/apartee-${cut}-reversed.svg`}
      alt={alt}
      width={size}
      height={size}
    />
  );
}

/** Symbol + wordmark, horizontal. Minimum 96 px wide. */
export function Lockup({ width = 120, className = "lockup" }: { width?: number; className?: string }) {
  return (
    <Themed
      className={className}
      colour="/brand/apartee-horizontal-colour.svg"
      reversed="/brand/apartee-horizontal-reversed.svg"
      alt="Apartee"
      width={Math.max(96, width)}
      height={Math.round((Math.max(96, width) * 256) / 907.12)}
    />
  );
}
