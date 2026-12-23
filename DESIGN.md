---
name: Micaforge
description: Open-source, cookie-free web analytics that shows the traffic AI sends you and the AI crawlers that read your site
colors:
  page: "#f3f3f5"
  panel: "#ffffff"
  raised: "#f3f3f5"
  well-2: "#f3f3f5"
  band: "#f7f7f8"
  rule: "#e4e4e7"
  rule-strong: "#d4d4d8"
  ink-strong: "#09090b"
  ink: "#18181b"
  ink-2: "#52525b"
  ink-3: "#6b6b74"
  on-ink: "#ffffff"
  ink-hover: "#27272a"
  ai-orange: "#f25a1d"
  ai-orange-ink: "#c2410c"
  ai-orange-lo: "#fff1ea"
  people-blue: "#2f6bff"
  people-blue-ink: "#1d4fd7"
  people-blue-2: "#82a6ff"
  people-blue-3: "#c9d8ff"
  danger: "#d92d20"
  danger-deep: "#b42318"
  success: "#067647"
  band-dark: "#09090b"
typography:
  display:
    fontFamily: "Geist, ui-sans-serif, system-ui, sans-serif"
    fontSize: "clamp(2.5rem, 5.4vw, 4.25rem)"
    fontWeight: 600
    lineHeight: 1.04
    letterSpacing: "0"
  headline:
    fontFamily: "Geist, ui-sans-serif, system-ui, sans-serif"
    fontSize: "clamp(1.875rem, 3.4vw, 2.75rem)"
    fontWeight: 600
    lineHeight: 1.1
    letterSpacing: "0"
  title:
    fontFamily: "Geist, ui-sans-serif, system-ui, sans-serif"
    fontSize: "1.375rem"
    fontWeight: 600
    lineHeight: 1.25
    letterSpacing: "0"
  body:
    fontFamily: "Geist, ui-sans-serif, system-ui, sans-serif"
    fontSize: "0.9375rem"
    fontWeight: 400
    lineHeight: 1.6
  data:
    fontFamily: "Geist Mono, ui-monospace, SFMono-Regular, Menlo, monospace"
    fontSize: "0.8125rem"
    fontWeight: 400
    fontFeature: "tnum 1, lnum 1"
  label:
    fontFamily: "Geist, ui-sans-serif, system-ui, sans-serif"
    fontSize: "0.75rem"
    fontWeight: 500
rounded:
  mark: "4px"
  sm: "6px"
  md: "10px"
  lg: "16px"
  pill: "999px"
spacing:
  "1": "0.25rem"
  "2": "0.5rem"
  "3": "0.75rem"
  "4": "1rem"
  "5": "1.25rem"
  "6": "1.5rem"
  "8": "2rem"
  "10": "2.5rem"
  "12": "3rem"
  "16": "4rem"
  "24": "6rem"
components:
  button-primary:
    backgroundColor: "{colors.ink-strong}"
    textColor: "{colors.panel}"
    rounded: "{rounded.sm}"
    padding: "0 1.25rem"
    height: "44px"
  button-primary-hover:
    backgroundColor: "#27272a"
    textColor: "{colors.panel}"
  button-secondary:
    backgroundColor: "{colors.raised}"
    textColor: "{colors.ink-strong}"
    rounded: "{rounded.sm}"
    padding: "0 1.25rem"
    height: "44px"
  button-secondary-hover:
    backgroundColor: "{colors.rule}"
  panel:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.ink}"
    rounded: "{rounded.md}"
    padding: "1.25rem"
  feature-frame:
    backgroundColor: "{colors.page}"
    rounded: "{rounded.lg}"
    padding: "24px"
  input:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.ink}"
    rounded: "{rounded.sm}"
    padding: "0.5rem 0.75rem"
    height: "40px"
  label-ai:
    textColor: "{colors.ai-orange-ink}"
  segment-selected:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.ink-strong}"
    rounded: "4px"
---

# Design System: Micaforge

## Overview

**Creative North Star: "The Morning Report"**

Micaforge is the analytics a small SaaS or developer-tool team opens with their first coffee and after every ship. The design is the category standard done carefully and calmly: a light grey page, white surfaces with no drawn edges, near-black type and controls, and charts that are read in a second. It sits beside Plausible, PostHog and Vercel in craft, and it refuses two things: the report wall of GA4, and decoration that needs explaining. Nothing in the interface is a metaphor. A button says what it does, a chart says what it measures, a label is the word a person would use.

There is one theme. There is no dark mode and no theme switch: the product is read at a desk in daylight, and one well-tuned light palette is easier to keep right than two. The one idea the eye should learn is a colour pair. **Blue is people. Orange is AI.** It holds on the homepage, in every chart, in table share bars, in badges, in the brand mark and in the emails.

Motion explains a change and nothing else: a figure counts to its new value, a chart morphs from the old range to the new one, a row slides to its new rank, a selection slides to the new choice, a live dot rings when data arrives, a popover grows from its button, a side sheet slides in from its edge. The homepage hero shows the idea: AI crawlers read one page often, AI answers send a person back now and then, and the counts give the Citation Gap. Everything is complete without motion, and nothing moves under reduced motion.

**Key Characteristics:**
- Light only: #f3f3f5 page in the app and docs, white page with #f7f7f8 bands on the site, white surfaces
- Surfaces separate by tone and space: no borders on containers, no divider lines, no pills
- Near-black primary buttons, grey filled secondary buttons; orange is never a button colour
- Blue for people and orange for AI, everywhere, and never as the only cue (line style or mark shape differs too)
- Geist for words, Geist Mono for code, paths and identifiers, tabular figures in tables; no negative tracking, no italics
- Plain words: "AI crawlers", "AI answers", "Dashboard", "Realtime"

## Colors

Zinc neutrals with one accent pair that carries meaning.

### Primary
- **AI Orange** (#f25a1d): AI traffic. The orange series in every chart, the AI band in the hero chart, the dot in the brand mark, AI rows' share bars (on #fff1ea), the "AI" badge border. **AI Orange Ink** (#c2410c, 5.2:1 on white) is the only orange used for text.

### Secondary
- **People Blue** (#2f6bff): people. The blue series in every chart, default table share bars (#edf2ff), the focus ring. Lighter steps #82a6ff and #c9d8ff split people by channel. **People Blue Ink** (#1d4fd7) for blue text.

### Tertiary
- **Danger** (#d92d20) and **Danger Deep** (#b42318 for text on its own wash): spoofed crawlers, robots.txt violations, "Not credited" verdicts, destructive actions.
- **Success** (#067647): verified identity, rises, "Cited".

### Neutral
- **Page** (#f3f3f5): the app and docs background, and the surface of pictures on the white marketing page.
- **Panel** (#ffffff): panels, the marketing page, inputs, raised segments.
- **Raised** (#f3f3f5): hover rows, segmented-control tracks, secondary buttons, a tone inside a panel.
- **Band** (#f7f7f8): tinted bands on the marketing page.
- **Rule** (#e4e4e7) and **Rule Strong** (#d4d4d8): chart grid and input outlines only. Never a container edge or a divider.
- **Ink Strong** (#09090b): headings, figures, primary buttons. **Ink** (#18181b): body. **Ink 2** (#52525b): secondary text. **Ink 3** (#6b6b74, 5.0:1 on white): the dimmest text allowed. **On Ink** (#fff) is text on an ink fill.
- **Band Dark** (#09090b): the one dark band on the homepage (open source), with white and #a1a1aa text.

### Named Rules
**The Two Audiences Rule.** Blue means a person and orange means AI, on every surface. Never use orange for a generic accent, a link, a checkbox or a call to action, and never use blue for an AI series.

**The People And Crawlers Apart Rule.** The two are never added together. A crawler fetches a page a hundred times to a person's one, so a sum of both is the crawlers' number under a name that says people. A screen shows one audience, or both side by side.

**The Not By Colour Alone Rule.** The people series is a smooth line and the AI series is a stepped or dashed line; tables carry a label or badge as well as a colour.

## Typography

**Display and Body Font:** Geist (variable, self-hosted, with system-ui fallback)
**Data Font:** Geist Mono (variable, self-hosted)

**Character:** One modern grotesk at several weights does all the talking; the mono face appears only for things that are literally code or data.

### Hierarchy
- **Display** (600, clamp 2.5rem to 4.25rem, 1.04): the homepage h1 only.
- **Headline** (600, clamp 1.875rem to 2.75rem, 1.1): section headings on the site.
- **Title** (600, 1.375rem, 1.25): feature titles on the site. In the app a panel title is 1.0625rem and a metric figure 1.75rem, both 600.
- **Body** (400, 15px UI / 17px marketing, 1.6): measure 54 to 62ch for marketing copy.
- **Label** (500, 12px, sentence case; table headers 12px ink-3). No uppercase tracked labels.

Letter-spacing is 0 everywhere except the spaced digits of a sign-in code.

### Named Rules
**The No Eyebrow Rule.** Nothing sits above a heading as a kicker. The heading carries itself.

**The Mono Means Data Rule.** Geist Mono is for snippets, paths, hostnames and identifiers. It is never a costume for "technical".

## Layout

The site uses a 1180px max wrap with clamp(16px, 4vw, 32px) side padding. Sections breathe at clamp(4rem, 9vw, 7.5rem) vertically; feature rows are two columns (5fr text / 7fr visual, flipped to 7fr / 5fr when the visual leads) that stack under 960px. The header is sticky at 64px with a translucent white background, no bottom edge, and a drawer under 960px. The homepage hero is two columns (text, then the one-page picture) that stack under 960px.

The app is a 232px left navigation on the page tone, grouped by question (Overview, AI traffic, Audience, Behavior, Health, Workspace), with the current screen on a white raised item, and a sticky 56px top bar on the page tone with the site, who is online (people and AI crawlers), filters and export. The navigation becomes a drawer under 1080px. Wide tables scroll inside their own container; the page never scrolls sideways at 390px.

Spacing is a 4px scale (tokens --mf-1 to --mf-32), with more space above a heading than below it.

## Elevation & Depth

Surfaces separate by tone and a soft, offset shadow, never by a drawn edge. Panels use the extra-small shadow; the homepage dashboard preview lifts more; menus, popovers, side sheets and the mobile drawer use the large shadow.

### Shadow Vocabulary
- **xs** (`0 1px 2px rgba(16,24,40,.04)`): panels, raised segments, top bar buttons.
- **md** (`0 1px 2px rgba(16,24,40,.04), 0 4px 12px rgba(16,24,40,.06)`): the page in the hero picture, the sign-in card.
- **lg** (`0 2px 4px rgba(16,24,40,.04), 0 12px 32px rgba(16,24,40,.10)`): dropdown menus, the navigation drawer.
- **hero** (`0 1px 2px rgba(16,24,40,.04), 0 24px 64px -12px rgba(16,24,40,.14)`): the homepage dashboard preview only.

### Named Rules
**The No Glow Rule.** Every shadow has an offset and a blur. No zero-offset coloured halos, no glowing borders.

## Shapes

4px on raised segments and small marks, 6px on controls, 10px on panels, 16px on homepage pictures, the dashboard preview and the sign-in card. No pills: "Demo data" and verdicts are plain small text with a drawn mark. The brand mark is a 24-unit tile with 6.5 corners: a white traffic line ending in the orange dot.

## Components

- **Buttons.** Filled, never outlined. Primary is near-black with white text; secondary is the raised grey; quiet is text only. Hover changes fill only; a press scales to 0.97.
- **Segmented controls** (audience switch, tabs of a card, chart steps). A raised-grey track; the chosen option sits on a white segment with an xs shadow that slides to the new choice. 
- **Date range** (PeriodPicker). One button with the name and the dates ("Last 30 days, Nov 24 to Dec 23"), an arrow on each side that steps to the neighbouring period, and a popover with the presets, two date fields and the comparison. Days are the site's own days.
- **Metric strip.** The totals sit above the chart: label, figure, then the change and the earlier value ("25% from 25,672"). The selected one sits on the raised tone and is what the chart draws. Each has a hint that says how it is counted. A changed figure counts to its new value.
- **Cards** (Breakdowns). One card for each question, with related lists behind a segmented control: name, count, share. Eight rows, 34px each. A row filters the dashboard.
- **Tables.** No rules between rows. 12px ink-3 headers, tabular figures, the row's share as a soft bar behind it (blue, or orange in AI tables), the raised tone on hover. Rows slide to a new rank when the data changes.
- **Charts** (TimeChart). The scale starts at zero and reaches the highest value; nothing is cut off. Round numbers on the axis, dates in the site's time zone, hairline grid #f1f1f3, 11px ink-3 labels. People are a smooth line that never leaves its points, crawlers a stepped one, both 2px with a light wash; the earlier period is a thin dashed grey line. The stretch to a day still running is dotted. One card under the cursor gives the date and every value. A click opens a day, a drag selects a stretch. Series on different scales are drawn in rows, each with its own axis, never on one plot. A new range morphs the old line into the new one.
- **Inputs.** White, rule-strong outline, 40px, focus ring = blue border plus a 3px blue wash. The only outlined things in the product.
- **Labels.** "AI" is the word in orange ink, no box. "Demo data" is ink-3 small text. Verdicts are coloured text with a drawn mark.
- **States.** Every panel has loading (soft placeholder bars that breathe slowly, then the content fades in), empty (a sentence naming what would fill it) and error (the problem and the recovery) states.
- **Emails.** Light card on #f4f4f5 with a dark-mode enhancement, the tile-and-dot mark drawn in table cells, near-black button, the code in a large mono panel; no images, no tracking pixel.

## Motion

Motion shows a change, a cause, an order or a live state. Ease-out `cubic-bezier(0.23, 1, 0.32, 1)` for arrivals, ease-in-out `cubic-bezier(0.77, 0, 0.175, 1)` for things that move on screen, `cubic-bezier(0.32, 0.72, 0, 1)` for sheets. 120ms for press and colour, 200ms for a control or popover, 280ms for a sheet or a reorder, about 320 to 420ms for a figure or a chart morph. Only transform and opacity, except the chart's own path. Every animation starts from what is on screen, so a second change mid-way never jumps. Under reduced motion all of it is off and the new state shows at once. The `motion` package drives figures and chart morphs; CSS and the Web Animations API do the rest.

## Do's and Don'ts

**Do**
- Label every illustrative figure "Demo data"; never invent a customer, metric or logo
- Use the colour pair for meaning and pair it with a second cue
- Write the plain word: AI crawlers, AI answers, visitors, crawls, Dashboard
- Animate only to show a change, keep it short and interruptible, complete without it, off under reduced motion
- Give every empty state the sentence that says what would fill it

**Don't**
- No theme switch, no dark mode
- No borders on containers, no divider lines, no pills or tags as decoration
- No italics, no negative letter-spacing, no uppercase tracked labels, no em dashes in UI text
- No section numbers and no code-styled breadcrumbs
- No orange buttons, links or generic accents
- No eyebrow above a heading, no gradient text, no glow
- No metaphors in the interface (no "pens", "record", "drum", "station")
- No grid of identical cards as a page's structure
- Never name a real company as violating robots.txt in demo material
