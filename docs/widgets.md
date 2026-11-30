# Home widgets

Home is your hub’s front page. Arrange widgets into sections to welcome new
members, organize streams or game sessions, and keep important links within reach.

## Add and configure a widget

1. Open the hub's **Home** and choose **Edit Home**.
2. Open **Widget library**. Search by name or choose **Community**, **Streaming**,
   **Roleplay**, or **Utility**. Choose a section if the page has several.
3. Choose **Add** on the widget you want. The editor selects the new widget and
   shows its settings.
4. Fill in the fields for that widget. Use the date and time controls for a
   schedule and the node picker to choose where a button leads. Widgets with
   event times show UTC so members can compare times across time zones.

The library includes 30 bundled RemedyLua starters in addition to FreeSpeak’s
built-in widgets. Whoever adds a RemedyLua starter needs permission to add
scripted widgets as well as permission to edit Home.

| Category | Examples |
| --- | --- |
| Community | Welcome steps, rules, announcements, upcoming events, support, and voice stages |
| Streaming | Stream status and schedule, clip links, broadcast checklist, and creator handoff |
| Roleplay | Session schedule, character and party cards, quests, scene boards, and initiative order |
| Utility | Quick links, release notes, service updates, and a featured resource |

## Reuse a section

While editing Home, open **Add a layout** to add a **Community welcome**,
**Event lobby**, or **Project workspace** to the current page. Edit and move
the widgets as you would in any other section.

Open **Section layout → Duplicate section** to copy a section on the same
page with its widget settings and role visibility. Posts, votes, and RSVPs
start fresh in the duplicate.

Use **Section layout → Export section layout** to save a `.fshome` file.
In another Home, use **Add a layout → Import section layout** to append it
to the current page. The file keeps the section title, grid, built-in widget
types, desktop and phone positions, and basic display options. Configure
text, links, images, and role visibility again in the destination. Widget
scripts, built-widget outlines, and live activity stay in the source hub.

## Automatic values and links

Hub presence uses the member and online counts supplied by FreeSpeak. Stream
status, service health, and supporter goals accept an optional key for data
published by the hub or an authorized bot. Configure a manual fallback for times
when the value is missing. Names and status fields are settings you control.

Widgets use the same sandbox as other FreeSpeak RemedyLua features. The starters
have no network or file access and run in the viewer's app while Home is open.
They don’t contact streaming platforms, collect support reports, or perform
moderation actions. A widget can offer a button for a permitted hub node or page.
The app asks before opening an external HTTPS link.

## Author a widget

A RemedyLua widget returns a table containing its name, its settings schema,
and a view function. Use the theme-aware `ui` constructors for text, rows, columns,
buttons, badges, dividers, and progress. The editor generates fields from the
schema, so each widget instance can have its own configuration.

```lua
return {
  name = "Welcome",
  settings = {
    { key = "headline", label = "Headline", type = "text", default = "Welcome to the hub" },
  },
  view = function(ctx)
    return ui.column {
      ui.text { ctx.settings.headline or "Welcome to the hub", size = "large" },
    }
  end,
}
```

The [bundled RemedyLua sources](../crates/freespeak-ui/assets/widgets/) show
working configurations for different types of widget. See the
[bot API](bot-api.md) for bot-published data.
