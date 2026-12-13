---
name: "Latch"
description: "A flat Material dark design system with light blue accents and GPU-composited cinematic motion for a personal secret and API key serving vault."
---

## Overview

**Latch** is a personal secret-serving web app for managing and serving API keys, tokens, and environment secrets to personal apps and AI agents. The personality is personal, direct, and unpretentious — built for a solo developer's daily workflow rather than an enterprise compliance suite.

The visual style is **Flat Material Dark**: deep slate-neutral surfaces layered by tone, crisp light blue (`#8ED5FF` / `#38BDF8`) primary actions, and zero drop shadows or glassmorphism. What makes it feel alive is **cinematic, hardware-friendly motion** — bold, choreographed entrances, vault-unseal reveals, and tactile micro-interactions built strictly on GPU-composited `transform` and `opacity` so they stay silky at 60fps even on low-end hardware.

## Colors

The palette is anchored by a bright, approachable light blue primary (`#38BDF8` seed) paired with deep slate-navy neutrals (`#0F1418` base surface) so light text never halates. Status hues (`success`, `error`) are reserved strictly for live endpoint health, key validity, and destructive revocation.

```yaml
colors:
  success: "#34D399"
  on-success: "#00291B"
  success-container: "#064E3B"
  on-success-container: "#A7F3D0"
  light:
    primary: "#00668A"
    on-primary: "#FFFFFF"
    primary-container: "#38BDF8"
    on-primary-container: "#004965"
    secondary: "#3B6379"
    on-secondary: "#FFFFFF"
    secondary-container: "#BDE5FF"
    on-secondary-container: "#40677E"
    tertiary: "#855300"
    on-tertiary: "#FFFFFF"
    tertiary-container: "#F1A02B"
    on-tertiary-container: "#613B00"
    error: "#BA1A1A"
    on-error: "#FFFFFF"
    error-container: "#FFDAD6"
    on-error-container: "#93000A"
    background: "#F5FAFF"
    on-background: "#171C20"
    surface: "#F5FAFF"
    surface-dim: "#D6DBDF"
    surface-bright: "#F5FAFF"
    surface-container-lowest: "#FFFFFF"
    surface-container-low: "#EFF4F9"
    surface-container: "#EAEEF3"
    surface-container-high: "#E4E9EE"
    surface-container-highest: "#DEE3E8"
    on-surface: "#171C20"
    surface-variant: "#D9E4ED"
    on-surface-variant: "#3E484F"
    outline: "#6E7980"
    outline-variant: "#BDC8D1"
    inverse-surface: "#2C3135"
    inverse-on-surface: "#EDF1F6"
    inverse-primary: "#7BD0FF"
  dark:
    primary: "#8ED5FF"
    on-primary: "#00354A"
    primary-container: "#38BDF8"
    on-primary-container: "#004965"
    secondary: "#A4CCE6"
    on-secondary: "#023449"
    secondary-container: "#214B61"
    on-secondary-container: "#92BAD4"
    tertiary: "#FFC176"
    on-tertiary: "#472A00"
    tertiary-container: "#F1A02B"
    on-tertiary-container: "#613B00"
    error: "#FFB4AB"
    on-error: "#690005"
    error-container: "#93000A"
    on-error-container: "#FFDAD6"
    background: "#0F1418"
    on-background: "#DEE3E8"
    surface: "#0F1418"
    surface-dim: "#0F1418"
    surface-bright: "#343A3E"
    surface-container-lowest: "#0A0F12"
    surface-container-low: "#171C20"
    surface-container: "#1B2024"
    surface-container-high: "#252B2E"
    surface-container-highest: "#303539"
    on-surface: "#DEE3E8"
    surface-variant: "#3E484F"
    on-surface-variant: "#BDC8D1"
    outline: "#87929A"
    outline-variant: "#3E484F"
    inverse-surface: "#DEE3E8"
    inverse-on-surface: "#2C3135"
    inverse-primary: "#00668A"
```

## Typography

**Mulish** gives headings a friendly, geometric character without feeling corporate. **Instrument Sans** keeps body copy and controls crisp at small sizes, and **Spline Sans Mono** renders API key prefixes, agent endpoints, and curl snippets with clear character distinction.

```yaml
typography:
  display-lg:
    fontFamily: "Mulish"
    fontSize: 40px
    fontWeight: 800
    lineHeight: 48px
    letterSpacing: -0.75px
  display-lg-mobile:
    fontFamily: "Mulish"
    fontSize: 28px
    fontWeight: 800
    lineHeight: 34px
    letterSpacing: -0.5px
  headline-lg:
    fontFamily: "Mulish"
    fontSize: 28px
    fontWeight: 700
    lineHeight: 36px
    letterSpacing: -0.25px
  headline-md:
    fontFamily: "Mulish"
    fontWeight: 700
    fontSize: 22px
    lineHeight: 28px
    letterSpacing: 0px
  title-md:
    fontFamily: "Instrument Sans"
    fontSize: 16px
    fontWeight: 600
    lineHeight: 24px
    letterSpacing: 0px
  body-md:
    fontFamily: "Instrument Sans"
    fontSize: 14px
    fontWeight: 400
    lineHeight: 21px
    letterSpacing: 0px
  label-lg:
    fontFamily: "Instrument Sans"
    fontSize: 14px
    fontWeight: 600
    lineHeight: 20px
    letterSpacing: 0.1px
  label-sm:
    fontFamily: "Instrument Sans"
    fontSize: 12px
    fontWeight: 500
    lineHeight: 16px
    letterSpacing: 0.2px
  mono-md:
    fontFamily: "Spline Sans Mono"
    fontSize: 13px
    fontWeight: 500
    lineHeight: 20px
    letterSpacing: 0px
  mono-sm:
    fontFamily: "Spline Sans Mono"
    fontSize: 12px
    fontWeight: 400
    lineHeight: 18px
    letterSpacing: 0px
```

## Layout & Spacing

A **Fixed-Max-Width Grid** (`1200px` max width) on desktop and a **Fluid Grid** on mobile, built on an 8px base unit with a 4px half-step. Generous whitespace separates the vault header, quick-serve endpoint strip, and secret rows so the interface feels calm and scannable.

```yaml
spacing:
  gutter-xs: 4px
  gutter-sm: 8px
  gutter-md: 16px
  gutter-lg: 24px
  gutter-xl: 32px
  section: 48px
  page-margin: 24px
```

## Elevation & Depth

Strictly **Flat Material**. Hierarchy is communicated through tonal surface steps (`surface` -> `surface-container-low` -> `surface-container` -> `surface-container-high`) and crisp 1px `outline-variant` borders. Do not use drop shadows, neon glow blurs, or `backdrop-blur` glassmorphism — flat tonal contrast keeps rendering fast and faithful on low-end GPUs.

## Shapes

Clean Material corner radii with subtle structural softness: `12px` for cards and drawers, `8px` for buttons and inputs, `9999px` for status pills and icon buttons.

```yaml
rounded:
  sm: 4px
  DEFAULT: 8px
  md: 12px
  lg: 16px
  xl: 24px
  full: 9999px
```

## Motion & Micro-interaction

Motion is **cinematic, weighty, and strictly GPU-composited**. Every entrance, vault-unseal reveal, shutter wipe, and drawer transition animates only `transform` and `opacity` — never `width`, `height`, `top`, `left`, or `filter: blur()`.

-   **Choreographed Entrance:** On load, the vault header, endpoint bar, and secret cards cascade in with staggered `45ms` delays using an exponential deceleration curve (`cubic-bezier(0.16, 1, 0.3, 1)`).
-   **Key Shutter Reveal:** Masking/unmasking a secret triggers a crisp horizontal `scaleX` shutter wipe and subtle `translateY` snap rather than expensive blur filters.
-   **Tactile Press & Hover:** Buttons and secret rows respond with crisp `translateY(-2px)` lift on hover and `scale(0.97)` press feedback.
-   **Accessibility:** All animations are wrapped in `@media (prefers-reduced-motion: reduce)` fallbacks.

```yaml
motion:
  state-change:
    duration: 140ms
    delay: 0ms
    timingFunction: cubic-bezier(0.2, 0, 0, 1)
  cinematic-enter:
    duration: 620ms
    delay: 0ms
    timingFunction: cubic-bezier(0.16, 1, 0.3, 1)
  shutter-wipe:
    duration: 340ms
    delay: 0ms
    timingFunction: cubic-bezier(0.22, 1, 0.36, 1)
  drawer-slide:
    duration: 420ms
    delay: 0ms
    timingFunction: cubic-bezier(0.16, 1, 0.3, 1)
```

## Voice & Content Strategy

-   **Tone:** Direct, personal, slightly playful developer voice — no corporate jargon or enterprise compliance fluff.
-   **Capitalisation:** Sentence case for headings and descriptions; concise verb-noun labels for actions (`Reveal`, `Copy Key`, `Add Secret`, `Rotate`, `Test Endpoint`).
-   **Numbers & Dates:** Use `tabular-nums` for hit counts, latency (`14ms`), and relative timestamps (`2m ago`).

## Components

Component implementations live as individual HTML sticker sheet files in
`components/`. Each file contains the canonical, styled HTML components with
`<!-- COMPONENT: name -->` comment markers. Read each file before use.

- **Badge** → `@components/badge.html` — `badge-numeric`, `badge-dot`
- **Button** → `@components/button.html` — `button-primary`, `button-icon`, `button-with-icon`
- **Card** → `@components/card.html` — `card-elevated`, `card-action`, `card-interactive`, `card-interactive-2`
- **Input Field** → `@components/input-field.html` — `input-field-text`, `input-field-icon`
