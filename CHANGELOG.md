# Changelog

## 0.0.5

- Code mods move to API 1.3. Mod authors build against `avenue-mod-api` 0.0.2.
- A mod can take over how traffic picks its routes or how the city computes demand. One mod owns each of these. If two of your mods claim the same one, the game loads neither and the launcher tells you which two clash.
- Several mods can adjust road travel costs together. The game applies their changes in load order.
- Mods can work with each other: one mod offers a service, another uses it, and the manifest names both ends.
- Community Fixes 0.1.0 sets which roads traffic prefers and the colours of the transport map.
- Buttons and readouts from mods now show in the mod panels of the HTML interface.
- A bulldozer run by a mod charges the city, as yours does.
- Removing a mod that added a budget line no longer stops the power simulation.
- A mod that founds a city no longer resets your starting funds.

## 0.0.4

- Streets, zones and buildings you place no longer vanish and come back when you zoom, rotate or scroll the city.
- Bulldozing no longer closes the game.

## 0.0.3

- On macOS, the engine bundled with the 0.0.2 launcher closed as soon as it loaded a mod. It now starts with mods on.
- In a Giant City, the camera scrolls to every edge of the city at any zoom.
- In a Giant City, clicking the far side of the city picks the right spot on the terrain.
- Shadows no longer stop the engine on older software graphics drivers.

## 0.0.2

- The launcher ships with the engine, so you can play right after installing it, even offline.
- Community Fixes, Auto-Save and Visual Clarity come with the launcher and install on first start.
- Community Fixes and Giant City install from the mod registry again. The 0.0.1 launcher refused them.
- The engine updates itself when the launcher opens and shows its progress on the Play button. You can turn this off in Settings. The launcher asks first when an update changes how mods or saves work.
- After an update, the launcher shows what changed.
- A new setup starts in full screen at your display's resolution, with the classic interface.
- Opening the region view no longer crashes the engine.
- The Windows engine no longer crashes when it runs its first script.

## 0.0.1

- First public build, for macOS (Apple Silicon and Intel) and Windows.
