# Widgets and News: design

Status: approved by the founder on 17 December 2026. This is step 3 of the [clean blue look](2026-12-17-blue-brand-design.md). Nothing is built, and it starts after steps 1 and 2. Part 3a has its [build plan](../plans/2026-12-17-widgets-3a.md).
Drawing: [widgets on the home screen](2026-12-17-blue-brand/widgets.png). The other screens are on the canvas page "Apps and wallpaper".

## Why

The founder asked for news articles, and for widgets people can set up themselves. The floating home has room beside the conversation, and a glance at news, weather or a note shouldn't need a question to the assistant.

**Decided by the founder:** news and configurable widgets, on the floating home, after steps 1 and 2. He then approved this design, with the three choices at the end.

## Goals

1. Add, move, resize, set up or remove a widget in a few seconds, with mouse, touch or keyboard.
2. Everything works without an assistant. With one, people can also ask in words.
3. No Plutos server. The computer talks to the news sites and the weather service directly.
4. What someone reads stays on their computer.

**It has failed if** the home feels crowded, if a widget slows the computer down, or if text in a news story can make the assistant do something.

## Not included

Widgets on the lock screen or the phone, news notifications, comments, accounts with news sites, paid stories, and a list of stories chosen by AI.

## Four parts, in order

| Part | What | Needs the internet |
|---|---|---|
| **3a** | The widget area, its edit mode, and six widgets: Clock, Jobs, Notes, Photos, Music, This computer | No |
| **3b** | The News app and the News widget | Yes |
| **3c** | The Weather widget, and the weather line in the morning brief | Yes |
| **3d** | Widgets that Plutos makes from a description | No |

Each part gets its own plan and can ship alone. "Add a widget" lists only what is built.

## The widget area

- It sits after the conversation, in two columns of 244 px with 16 px between them.
- Sizes: Small is 244 by 216, Wide is 504 by 216, Tall is 504 by 372. A widget lists the sizes it supports.
- Widgets fill the first free place from the top. They never overlap, and leave no gaps after a move.
- The conversation may shrink to 480 px. Below a 1,344 px wide screen there is one column, and below 1,084 px the widgets open from "Widgets" in the side panel. If they are taller than the screen, the area scrolls by itself.
- Layout and settings are saved for each person on this computer.
- A widget that fails shows its name and "Not available right now". It never takes the home down with it.

**Edit mode** opens from "Change widgets". Drag to move, pull the corner to resize, press the cross to remove. With the keyboard, arrows move the chosen widget and a menu offers Size, Set up and Remove. Screen readers hear the new place. Removing a widget deletes nothing inside it, and Undo is offered.

**Asking:** "Put football news on my home screen" shows the widget first, with Add it, Change it and Not now.

## News

**Where stories come from.** The feeds (RSS or Atom) that news sites offer. People turn sites on, or paste a site's address and Plutos looks for its feed. An address with no feed says "This site doesn't offer its stories to apps. You can still open it in the browser."

**What is shown.** Only what the site puts in its feed, always with the site's name and a link to the original.

| The feed has | The reading page shows |
|---|---|
| The whole story | The story, "Open the website" and "Sum it up" |
| A headline and summary | Both, and "Read it on the website". There is no summary button |

Plutos doesn't copy the rest of a page from the website. Sites set their own terms. The ones I found allow personal or non-commercial use, and want the source named and a link back.

**Topics** belong to sites: each site is in one topic, and people can change it. Nothing guesses a story's topic.

**Saved stories** are kept until removed. Others are deleted after 14 days. Offline, the app says when the stories were fetched.

**Summaries** are made only when someone presses "Sum it up". Beside the button it says where the assistant works: "on this computer", or "in the cloud: this story will be sent". Below the summary: "It can get things wrong."

## Weather

- There is no weather in Plutos today. The first-run switch only saves a choice, so the line "Rain from 3 PM" in the home drawings waits for this part.
- **Source: MET Norway.** It is free, also for paid products. It requires the app to name itself, and answers to be kept for 3 hours (30 minutes in the Nordic countries).
- MET Norway asks an app with a lot of traffic to send it all through one relay, which goal 3 rules out. Ask them before release. Its data licence and the credit it wants must also be read first.
- Not proposed: Open-Meteo. Its free service is for non-commercial use, and 10,000 requests a day would be shared by everyone.
- The place is typed, and found in a list kept on the computer. "Use my location" follows the existing switch and is off until chosen. The position is rounded to about 1 km before it is sent.

## Safety and privacy

- Web pages in Plutos keep having no internet access. One small Rust service fetches feeds, pictures and weather, over HTTPS only, with limits on size, time and redirects. It refuses addresses on the home network.
- It sends no cookies and nothing about the person. A site still sees the computer's internet address, and the app says so.
- Story text is stored as plain text and drawn as text, never as a page. Pictures are decoded and re-encoded in a separate sandboxed process.
- To an assistant, a story is outside content. A summary request has no tools, so a story can't start a job or open a file.
- Widgets Plutos makes run like made apps today: no internet, and only their own data.
- Nothing is fetched on a metered connection or battery saver unless someone presses refresh.

## Approaches considered

| | What | Trade-off |
|---|---|---|
| **News A, proposed** | Read the sites' own feeds | No cost, no middleman. Some sites have no feed, or only summaries |
| News B | A paid news service | More sites and real topics, but it costs money per person, needs a key, and sees what people read |
| News C | The assistant looks for news each morning | Needs an assistant, costs its user money, and can invent or miss things |
| **Widgets A, proposed** | Beside the conversation, in a tidy grid | Always neat. Less freedom |
| Widgets B | Anywhere on the wallpaper | Most freedom, but windows hide them and screens of other sizes break the layout |

## Testing

- Layout: every mix of sizes, at 1280, 1366, 1440 and 1920 px wide, text scale 2, and right to left.
- Edit mode by keyboard alone, with a screen reader, and with Reduce motion on.
- Feeds: broken, huge, slow, endless redirects, odd characters, scripts in the text, a story that tells the assistant to delete files.
- No internet, a site that has gone, a full disk, a clock that is wrong.
- Contrast as in the clean look, on all four wallpapers and on a person's own photo.
- The home opens as fast with eight widgets as with none, within 50 ms.

## Decided with the approval

1. **News sites at the start:** none is turned on. The app suggests a short list for the person's country, with each site's terms read first.
2. **A new person starts without widgets.** The wallpaper and the conversation come first, and "Widgets" is in the side panel.
3. **The weather source is MET Norway,** after asking them about traffic.

## Left to the builder

The file format for layouts, how often each widget refreshes within the limits above, exact spacing, and the order of rows in each settings page.
