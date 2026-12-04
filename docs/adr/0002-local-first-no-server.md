# Local-first, with no server and no accounts

Bloodhound is built for one person. The app fetches feeds itself, groups Articles into Stories on the machine it runs on, and keeps everything in a local database; there is no hosted service, no account and no sync. A server would give continuous fetching and shared grouping work, but it costs money to run, needs operating, and makes a personal tool depend on something that can go away.

## Consequences

- The app only fetches while it is open. Feeds hold only their latest items, so after days closed, Stories from the gap will be missing or thinly covered.
- Fetching, grouping, filing into Beats and coverage by Bloc must work with nothing else running. Only writing Briefings needs a model service, and that writer is swappable between a local model and a paid API.
