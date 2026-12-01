import PleyModel
import PleyPlayer
import PleyPlayerViews
import PleyScreens
import SwiftUI

/// Pley's own controls over Apple TV's video, as the other TV apps draw
/// theirs (Android TV, Samsung, Roku): the title and what plays (an
/// episode's label) at the top left, how it plays ("Direct play") and the
/// time at the top right; the scrubber with the time played and the time
/// left; and a row of buttons: Episodes and Chapters at the left,
/// Previous, Play or Pause and Next in the middle, Subtitles, Audio,
/// Quality, Speed and Details at the right. Skip Intro, Skip Credits and
/// Up Next show over the video at the bottom right.
///
/// - Hidden, Select, Up or Down shows them, on Play/Pause; Left and Right
///   seek 10 s at once, and show them on the scrubber. Play/Pause, the
///   remote's key, plays and pauses from anywhere.
/// - On the scrubber, Left and Right move where it goes, 10 s a press;
///   Select goes there, and so does the scrubber by itself 5 s after the
///   last press. Menu lets it go.
/// - They hide 5 s after the last press while it plays, and stay while
///   paused or a menu is open. Menu hides them, then closes the player.
/// - Skip shows by itself for its first 8 s, with the focus, so Select
///   skips; then only with the controls. Up Next's Play now and Cancel
///   take the focus while it shows and the controls don't.
struct PlayerControls: View {
    @ObservedObject var controller: PlaybackController
    let onFindSubtitles: () -> Void
    let onClose: () -> Void

    @State private var shown = true
    /// Counts presses, so the wait to hide starts over with each.
    @State private var activity = 0
    /// Where the scrubber will go, while one is being chosen.
    @State private var target: Int?
    @State private var details = false
    @FocusState private var focus: Control?
    @Environment(\.palette) private var palette
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    enum Control: Hashable {
        case catcher, scrubber, playPause, previous, next, skip, upNextPlay, upNextCancel
    }

    /// How far a press moves the scrubber, how long the controls stay, and
    /// how long a scrub waits before it goes by itself.
    static let stepMs = 10_000
    static let hideSeconds: Double = 5
    static let scrubSeconds: Double = 5

    private var state: PlayerState { controller.state }
    private var playing: Bool { state.phase == .playing || state.phase == .buffering }

    var body: some View {
        ZStack {
            // Hidden, a button over the whole video takes the focus: Select
            // and the arrows act on the video through it.
            if !shown {
                Button(action: { show(on: .playPause) }) { Color.clear }
                    .buttonStyle(CatcherStyle())
                    .focused($focus, equals: .catcher)
                    .onMoveCommand(perform: moved)
                    .accessibilityLabel(state.title)
                    .accessibilityHint("Shows the player's controls")
            }
            if shown {
                VStack(spacing: 0) {
                    top
                    Spacer(minLength: 0)
                    bottom
                }
                .padding(.horizontal, 96)
                .padding(.vertical, 56)
                .background { scrim }
                .transition(.opacity)
            }
            overlay
        }
        .animation(reduceMotion ? nil : .easeInOut(duration: 0.2), value: shown)
        .onPlayPauseCommand { toggle() }
        .onExitCommand(perform: exit)
        .onChange(of: focus) { _, _ in touch() }
        .task(id: "\(activity) \(shown) \(playing) \(target ?? -1)") { await hideLater() }
        .task(id: target) { await scrubLater() }
        // Play/Pause first, never the scrubber, which takes the arrows for itself.
        .defaultFocus($focus, .playPause)
        .onAppear { focus = .playPause }
        .sheet(isPresented: $details) {
            PlayerDetailsView(state: state).padding(60)
        }
    }

    // MARK: Parts

    private var top: some View {
        HStack(alignment: .top) {
            VStack(alignment: .leading, spacing: 6) {
                Text(state.title)
                    .font(.headline)
                    .lineLimit(1)
                if let subtitle = state.subtitle, !subtitle.isEmpty {
                    Text(subtitle)
                        .font(.callout)
                        .foregroundStyle(palette[.muted])
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 40)
            HStack(spacing: 24) {
                if let method = state.methodLabel {
                    Text(method)
                        .font(.callout.weight(.semibold))
                        .foregroundStyle(palette[.success])
                        .padding(.horizontal, 16)
                        .padding(.vertical, 6)
                        .background(palette[.success].opacity(0.16), in: RoundedRectangle(cornerRadius: 8))
                }
                TimelineView(.everyMinute) { context in
                    Text(context.date.formatted(Date.FormatStyle(date: .omitted, time: .shortened)
                        .locale(ShownLanguage.locale)))
                        .font(.callout.monospacedDigit())
                }
            }
        }
        .accessibilityElement(children: .combine)
    }

    private var bottom: some View {
        VStack(spacing: 28) {
            scrubber
            HStack(spacing: 20) {
                HStack(spacing: 20) {
                    episodes
                    chapters
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                HStack(spacing: 28) {
                    if state.hasPrevious {
                        iconButton("backward.end.fill", localized("Previous"), id: .previous) { controller.playPrevious() }
                    }
                    iconButton(playing ? "pause.fill" : "play.fill", playing ? localized("Pause") : localized("Play"),
                               id: .playPause, large: true) { toggle() }
                    if state.hasNext {
                        iconButton("forward.end.fill", localized("Next"), id: .next) { controller.playNext() }
                    }
                }
                HStack(spacing: 20) {
                    subtitles
                    audio
                    quality
                    speed
                    Button { details = true } label: { Image(systemName: "info.circle") }
                        .buttonStyle(PlayerIconStyle())
                        .accessibilityLabel("Details")
                        .accessibilityIdentifier("player.details")
                }
                .frame(maxWidth: .infinity, alignment: .trailing)
            }
            .focusSection()
        }
    }

    /// The time played, the bar, and the time left; while one is being
    /// chosen, where it will go, over the bar.
    private var scrubber: some View {
        let duration = max(state.durationMs, 1)
        let at = target ?? state.positionMs
        return VStack(spacing: 14) {
            HStack {
                Text(Words.clock(ms: at))
                Spacer()
                Text(verbatim: "−" + Words.clock(ms: max(state.durationMs - at, 0)))
            }
            .font(.callout.monospacedDigit())
            Scrubber(position: Double(state.positionMs) / Double(duration),
                     buffered: Double(state.bufferedMs) / Double(duration),
                     target: target.map { Double($0) / Double(duration) },
                     focused: focus == .scrubber)
                .focusable()
                .focused($focus, equals: .scrubber)
                .onMoveCommand(perform: moved)
                .onTapGesture { commitScrub() }
                .accessibilityElement()
                .accessibilityLabel("Position")
                .accessibilityValue(Words.clock(ms: at))
                .accessibilityAdjustableAction { direction in
                    scrub(by: direction == .increment ? Self.stepMs : -Self.stepMs)
                }
                .accessibilityIdentifier("player.scrubber")
        }
    }

    /// The video darkens under the controls, at the top and the foot.
    private var scrim: some View {
        VStack(spacing: 0) {
            LinearGradient(colors: [.black.opacity(0.75), .clear], startPoint: .top, endPoint: .bottom)
                .frame(height: 260)
            Spacer(minLength: 0)
            LinearGradient(colors: [.clear, .black.opacity(0.85)], startPoint: .top, endPoint: .bottom)
                .frame(height: 420)
        }
        .ignoresSafeArea()
        .allowsHitTesting(false)
    }

    /// Skip, or Up Next's card, at the bottom right.
    @ViewBuilder private var overlay: some View {
        VStack {
            Spacer()
            HStack {
                Spacer()
                if let card = state.upNext {
                    upNext(card)
                } else if let label = state.skipLabel, state.skipShown(withControls: shown) {
                    Button(label) { controller.skip() }
                        .buttonStyle(.pleyPrimary)
                        .focused($focus, equals: .skip)
                        .accessibilityIdentifier("player.skip")
                        .onAppear { if !shown { focus = .skip } }
                }
            }
        }
        .padding(.horizontal, 96)
        // Above the controls' row when they show.
        .padding(.bottom, shown ? 260 : 80)
    }

    private func upNext(_ card: UpNextCard) -> some View {
        VStack(alignment: .leading, spacing: 18) {
            Text(card.heading).font(.callout).foregroundStyle(palette[.muted])
            Text(card.title).font(.headline).lineLimit(2)
            HStack(spacing: 20) {
                Button(card.playLabel) { controller.playNext() }
                    .buttonStyle(.pleyPrimary)
                    .focused($focus, equals: .upNextPlay)
                Button("Cancel") { controller.cancelUpNext() }
                    .buttonStyle(.pleyOutlined)
                    .focused($focus, equals: .upNextCancel)
            }
        }
        .padding(32)
        .frame(maxWidth: 720, alignment: .leading)
        .background(palette[.surface].opacity(0.94), in: RoundedRectangle(cornerRadius: 20, style: .continuous))
        .onAppear { if !shown { focus = .upNextPlay } }
        .accessibilityIdentifier("player.upNext")
    }

    // MARK: Menus

    @ViewBuilder private var episodes: some View {
        if let list = state.episodes {
            Menu {
                if state.canShuffle {
                    Toggle("Shuffle", isOn: Binding(get: { state.shuffling }, set: { _ in controller.toggleShuffle() }))
                }
                Section(list.position ?? "") {
                    ForEach(list.entries) { entry in
                        Button { controller.play(entry) } label: {
                            choice(entry.title, detail: entry.detail, selected: entry.current)
                        }
                        .disabled(entry.played)
                    }
                }
            } label: {
                Image(systemName: "list.bullet.rectangle")
            }
            .menuStyle(.button)
            .buttonStyle(PlayerIconStyle())
            .accessibilityLabel(list.title)
            .accessibilityIdentifier("player.episodes")
        } else if state.canShuffle {
            Button { controller.toggleShuffle() } label: { Image(systemName: "shuffle") }
                .buttonStyle(PlayerIconStyle(on: state.shuffling))
                .accessibilityLabel("Shuffle")
                .accessibilityValue(state.shuffling ? Text("On") : Text("Off"))
        }
    }

    @ViewBuilder private var chapters: some View {
        if !state.chapters.isEmpty {
            Menu {
                ForEach(state.chapters) { chapter in
                    Button { controller.jumpToChapter(chapter.index) } label: {
                        choice(chapter.label, detail: Words.clock(ms: chapter.startMs), selected: chapter.current)
                    }
                }
            } label: {
                Image(systemName: "list.bullet")
            }
            .menuStyle(.button)
            .buttonStyle(PlayerIconStyle())
            .accessibilityLabel("Chapters")
        }
    }

    @ViewBuilder private var subtitles: some View {
        if !state.subtitles.isEmpty || state.canFindSubtitles {
            Menu {
                Section {
                    ForEach(state.subtitles) { track in
                        Button {
                            controller.selectSubtitle(track.id == MenuChoice.off ? nil : Int(track.id))
                        } label: {
                            choice(track.label, detail: track.detail, selected: track.selected)
                        }
                    }
                }
                if state.canFindSubtitles {
                    Button(action: onFindSubtitles) { Label("Find Subtitles…", systemImage: "magnifyingglass") }
                }
                if state.canSyncSubtitles {
                    Menu {
                        Button("Earlier") { controller.moveSubtitles(steps: -1) }
                        Button("Later") { controller.moveSubtitles(steps: 1) }
                        Button("Reset") { controller.setSubtitleOffset(0) }
                            .disabled(state.subtitleOffsetMs == 0)
                    } label: {
                        choice(localized("Subtitle sync"), detail: state.subtitleOffsetLabel, selected: false)
                    }
                }
                ForEach(state.subtitleStyleMenus) { menu in
                    Menu {
                        ForEach(menu.choices) { option in
                            Button { controller.setSubtitleStyle(menu.kind, option.id) } label: {
                                choice(option.label, detail: option.detail, selected: option.selected)
                            }
                        }
                    } label: {
                        choice(menu.title, detail: menu.summary, selected: false)
                    }
                }
            } label: {
                Image(systemName: "captions.bubble")
            }
            .menuStyle(.button)
            .buttonStyle(PlayerIconStyle())
            .accessibilityLabel("Subtitles")
            .accessibilityIdentifier("player.subtitles")
        }
    }

    @ViewBuilder private var audio: some View {
        if state.audio.count > 1 {
            Menu {
                ForEach(state.audio) { track in
                    Button { if let index = Int(track.id) { controller.selectAudio(index) } } label: {
                        choice(track.label, detail: track.detail, selected: track.selected)
                    }
                }
            } label: {
                Image(systemName: "waveform")
            }
            .menuStyle(.button)
            .buttonStyle(PlayerIconStyle())
            .accessibilityLabel("Audio")
            .accessibilityIdentifier("player.audio")
        }
    }

    private var quality: some View {
        Menu {
            ForEach(state.qualities) { option in
                Button { controller.selectQuality(option.id) } label: {
                    choice(option.label, detail: option.detail, selected: option.selected)
                }
            }
        } label: {
            Image(systemName: "slider.horizontal.3")
        }
        .menuStyle(.button)
        .buttonStyle(PlayerIconStyle())
        .accessibilityLabel("Quality")
        .accessibilityValue(state.quality)
        .accessibilityIdentifier("player.quality")
    }

    private var speed: some View {
        Menu {
            ForEach(state.speeds) { option in
                Button { if let value = Double(option.id) { controller.setSpeed(value) } } label: {
                    choice(option.label, detail: nil, selected: option.selected)
                }
            }
        } label: {
            Image(systemName: "gauge.with.dots.needle.67percent")
        }
        .menuStyle(.button)
        .buttonStyle(PlayerIconStyle())
        .accessibilityLabel("Speed")
        .accessibilityValue(state.speedLabel)
        .accessibilityIdentifier("player.speed")
    }

    /// A menu's choice: its words, its second line, a checkmark when in use.
    @ViewBuilder private func choice(_ label: String, detail: String?, selected: Bool) -> some View {
        if selected {
            Label {
                Text(label)
                if let detail, !detail.isEmpty { Text(detail) }
            } icon: {
                Image(systemName: "checkmark")
            }
        } else {
            Text(label)
            if let detail, !detail.isEmpty { Text(detail) }
        }
    }

    private func iconButton(_ symbol: String, _ label: String, id: Control, large: Bool = false,
                            action: @escaping () -> Void) -> some View {
        Button(action: action) { Image(systemName: symbol) }
            .buttonStyle(PlayerIconStyle(large: large))
            .focused($focus, equals: id)
            .accessibilityLabel(label)
            .accessibilityIdentifier("player.\(id)")
    }

    // MARK: What the remote does

    private func toggle() {
        if playing { controller.pause() } else { controller.play() }
        touch()
    }

    /// Hidden, Left and Right seek at once and show the scrubber, Up and
    /// Down show the controls; on the scrubber, Left and Right move where it goes.
    private func moved(_ direction: MoveCommandDirection) {
        switch (shown, focus, direction) {
        case (false, _, .left), (false, _, .right):
            controller.seek(byMs: direction == .left ? -Self.stepMs : Self.stepMs)
            show(on: .scrubber)
        case (false, _, _):
            show(on: .playPause)
        case (true, .scrubber, .left):
            scrub(by: -Self.stepMs)
        case (true, .scrubber, .right):
            scrub(by: Self.stepMs)
        case (true, .scrubber, .down):
            // A view that takes the arrows takes them all, so the focus is moved
            // from it here: down to Play/Pause, as the row is below it.
            focus = .playPause
            touch()
        case (true, .scrubber, .up):
            touch()
        default:
            touch()
        }
    }

    private func scrub(by deltaMs: Int) {
        let from = target ?? state.positionMs
        let end = max(state.durationMs - 1_000, 0)
        target = min(max(from + deltaMs, 0), end)
        touch()
    }

    private func commitScrub() {
        if let target {
            controller.seek(toMs: target)
            self.target = nil
        } else {
            toggle()
        }
        touch()
    }

    /// Menu: a scrub is let go, then the controls hide, then the player closes.
    private func exit() {
        if target != nil {
            target = nil
        } else if shown {
            shown = false
            focus = .catcher
        } else {
            onClose()
        }
    }

    private func show(on control: Control) {
        shown = true
        touch()
        Task { @MainActor in
            await Task.yield()
            focus = control
        }
    }

    private func touch() {
        activity &+= 1
    }

    /// Hides the controls `hideSeconds` after the last press while it plays.
    private func hideLater() async {
        guard shown, playing, target == nil, !details else { return }
        try? await Task.sleep(for: .seconds(Self.hideSeconds))
        guard !Task.isCancelled else { return }
        shown = false
        focus = .catcher
    }

    /// A scrub goes by itself `scrubSeconds` after the last press.
    private func scrubLater() async {
        guard target != nil else { return }
        try? await Task.sleep(for: .seconds(Self.scrubSeconds))
        guard !Task.isCancelled, let target else { return }
        controller.seek(toMs: target)
        self.target = nil
    }
}

/// The bar: what's buffered, what played in the accent, and while a scrub
/// is chosen, where it goes; thicker, with its knob, while it has the focus.
private struct Scrubber: View {
    let position: Double
    let buffered: Double
    let target: Double?
    let focused: Bool
    @Environment(\.palette) private var palette

    var body: some View {
        GeometryReader { geometry in
            let width = geometry.size.width
            let height: CGFloat = focused ? 12 : 8
            let shownAt = min(max(target ?? position, 0), 1)
            ZStack(alignment: .leading) {
                Capsule().fill(Color.white.opacity(0.25))
                Capsule().fill(Color.white.opacity(0.45)).frame(width: width * min(max(buffered, 0), 1))
                Capsule().fill(palette[.accent]).frame(width: width * min(max(position, 0), 1))
                if focused {
                    Circle()
                        .fill(Color.white)
                        .overlay(Circle().stroke(palette[.accent], lineWidth: 4))
                        .frame(width: 32, height: 32)
                        .offset(x: width * shownAt - 16)
                }
            }
            .frame(height: height)
            .frame(maxHeight: .infinity)
        }
        .frame(height: 36)
        .animation(.easeOut(duration: 0.15), value: focused)
    }
}

/// The controls' round symbols: white on the video, a circle of the accent
/// behind the one with the focus; `on`, the accent's color while not focused.
private struct PlayerIconStyle: ButtonStyle {
    var large = false
    var on = false

    func makeBody(configuration: Configuration) -> some View {
        Look(configuration: configuration, large: large, on: on)
    }

    private struct Look: View {
        let configuration: Configuration
        let large: Bool
        let on: Bool
        @Environment(\.isFocused) private var focused
        @Environment(\.palette) private var palette

        var body: some View {
            configuration.label
                .font(.system(size: large ? 44 : 32, weight: .semibold))
                .foregroundStyle(focused ? palette[.accentFg] : on ? palette[.accent] : Color.white)
                .frame(width: large ? 100 : 80, height: large ? 100 : 80)
                .background(Circle().fill(focused ? palette[.accent] : Color.clear))
                .scaleEffect(configuration.isPressed ? 0.94 : 1)
                .animation(.easeOut(duration: 0.15), value: focused)
        }
    }
}

/// The hidden controls' catcher: draws nothing, focused or not.
private struct CatcherStyle: ButtonStyle {
    func makeBody(configuration: Configuration) -> some View {
        configuration.label.contentShape(Rectangle())
    }
}
