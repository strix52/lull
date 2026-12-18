# Steam Workshop and web wallpapers

Steam Workshop distributes a wallpaper's files and metadata. The item type determines what must run. Wallpaper Engine's Workshop backups come from `steamapps/workshop/content/431960/<item-id>`. Its editor publishes a project and manages updates for that item. A Workshop link identifies the item, while its local files determine whether another player can use it. [Workshop files](https://help.wallpaperengine.io/en/steam/backup.html) · [Publishing workflow](https://docs.wallpaperengine.io/en/scene/first/publishing.html)

| Type | What ships | Fit for a small Windows app |
|---|---|---|
| Video | A pre-rendered clip, typically MP4 for Workshop uploads. | Play a user-selected local video with Windows decoding. For a subscribed item the user already has, consider a file picker first. Add folder discovery only if manual selection becomes painful. |
| Scene | A renderer project, typically distributed in a `scene.pkg`. Layers, particles, shaders, timelines, audio reaction and SceneScript can affect every frame. | Treat scene compatibility as a separate renderer and compatibility project. Wrapping video playback cannot reproduce these effects. Ask for specific examples before investing in it. |
| Web | HTML, CSS, JavaScript, assets and project metadata. Author properties and desktop-specific behavior can depend on Wallpaper Engine APIs. | Ordinary local HTML is a feasible second backend. Full compatibility with Workshop web projects would require testing the APIs those projects use. |
| Application | A standalone program chosen as wallpaper. | Executing wallpaper applications changes the product's trust and maintenance requirements. Keep this outside the first version. |

[Wallpaper Engine types](https://store.steampowered.com/app/431960/Wallpaper_Engine/) · [Designer reference](https://docs.wallpaperengine.io/en/) · [Web project files](https://docs.wallpaperengine.io/en/web/first/gettingstarted.html) · [Scene packages](https://help.wallpaperengine.io/en/functionality/editingwallpapers.html)

## A web link can mean three different things

1. **Direct media link.** An explicit download of a permitted MP4 can become a local file. Playback can use the existing renderer and hold no network connection.
2. **Clip page.** A Steam Workshop or video-platform page is a web page. A URL alone provides no guarantee of a reusable media file. Keep site-specific downloaders and Workshop subscription handling out of the first release.
3. **Live webpage.** A site, dashboard, shader demo, clock or other interactive wallpaper needs a browser. WebView2 would be a reasonable opt-in backend. Start it only for a web wallpaper and benchmark a simple CSS clock separately from a busy WebGL scene. Hide and try to suspend it when covered, then close the controller after a longer idle period if process memory is still material. WebView2 suspension is best effort and can resume on navigation. Keep the video path independent of browser lifetime.

If we add websites, start with local HTML from a folder the user selected. Treat the code as untrusted, keep a separate wallpaper profile, mute audio by default, and keep permissions, downloads, dialogs, browser login state and native bridges out of the wallpaper host. Add arbitrary HTTPS pages only for a specific use case that needs live data. A locally rendered clock or a periodically refreshed image can meet many dashboard needs with less resident work. [WebView2 suspension behavior](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2_3?view=webview2-1.0.2470.35)

## Decision for the prototype

Support local MP4 and use a real user clip sample before adding another renderer. Keep a narrow boundary between desktop placement, the pause policy, and the content renderer. Add a web backend if a concrete wallpaper needs it and the measured cost fits. Leave Steam integration and scene compatibility as separate decisions. The desktop host can be learned from mature apps and still be implemented independently in Rust.
