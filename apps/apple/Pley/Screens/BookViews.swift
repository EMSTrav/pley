import PleyModel
import PleyPlayer
import PleyPlayerViews
import PleyScreens
import SwiftUI

/// An audiobook's page (docs/APPLE.md, Audiobooks): its cover, its series
/// and place in it, who wrote and reads it, its year, length and parts,
/// how far the profile is in it, Play (Resume, Listen again) with From the
/// start, Mark as finished and Download beside it, the summary, and its
/// chapters (a book in one file) or parts; a row plays the book from it,
/// or pauses and plays on while it is the one playing.
struct BookView: View {
    @ObservedObject private var app: AppModel
    @ObservedObject private var music: MusicPlayback
    @StateObject private var model: BookModel
    @Environment(\.dynamicTypeSize) private var typeSize
    private let layout = WideLayout()

    init(app: AppModel, itemId: Int) {
        self.app = app
        music = app.music
        _model = StateObject(wrappedValue: BookModel(app: app, itemId: itemId))
    }

    var body: some View {
        content
            .navigationTitle(model.page?.title ?? "")
            #if os(iOS)
            .navigationBarTitleDisplayMode(.inline)
            #endif
            .task { await model.load() }
            .reloads(app) { await model.load() }
    }

    @ViewBuilder private var content: some View {
        switch model.state {
        case .loading:
            StateView(kind: .loading)
        case .notFound:
            StateView(kind: .empty(symbol: "book", text: BookWords.notFound, action: nil))
        case .failed(let why):
            StateView(kind: .failed(title: localized("Couldn't load this audiobook"), why: why) {
                Task { await model.load() }
            })
        case .loaded:
            if let page = model.page {
                loaded(page)
            } else {
                StateView(kind: .loading)
            }
        }
    }

    private func loaded(_ page: BookPage) -> some View {
        let gutter = Metrics.gutter(regular: layout.wide)
        let size: CGFloat = layout.wide ? 240 : 180
        let stack = typeSize.isAccessibilitySize || !layout.wide
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 14))
            : AnyLayout(HStackLayout(alignment: .bottom, spacing: 24))
        return ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                stack {
                    ServerImage(app: app, paths: page.posters, width: size, symbol: "book")
                        .frame(width: size, height: size)
                        .clipShape(RoundedRectangle(cornerRadius: Metrics.corner))
                        .shadow(radius: 6, y: 2)
                        .accessibilityHidden(true)
                    heading(page)
                }
                if page.started || page.finished { progress(page) }
                actions(page)
                if let summary = page.summary {
                    Text(summary).frame(maxWidth: 760, alignment: .leading)
                }
                rows(page)
            }
            .padding(.horizontal, gutter)
            .padding(.vertical, 16)
            .frame(maxWidth: 900, alignment: .leading)
        }
        .refreshable { await model.load() }
        .accessibilityIdentifier("book.page")
    }

    private func heading(_ page: BookPage) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if let series = page.series {
                Text(series).font(.subheadline.weight(.semibold)).foregroundStyle(.secondary)
            }
            Text(page.title)
                .font(.title.bold())
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("book.title")
            if let by = page.writtenBy { Text(by).font(.title3) }
            if let read = page.readBy { Text(read).foregroundStyle(.secondary) }
            if !page.facts.isEmpty { Text(page.facts).foregroundStyle(.secondary) }
            if !page.genres.isEmpty {
                Text(page.genres.joined(separator: ", ")).font(.subheadline).foregroundStyle(.secondary)
            }
        }
    }

    /// How far the profile is: a bar, the share heard and the time left, and the part it goes on from.
    private func progress(_ page: BookPage) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            ProgressView(value: page.fraction)
                .frame(maxWidth: 420)
                .accessibilityHidden(true)
            let line = [page.progress, page.resumesIn].filter { !$0.isEmpty }.joined(separator: " · ")
            if !line.isEmpty {
                Text(line).font(.subheadline).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("book.progress")
    }

    private func actions(_ page: BookPage) -> some View {
        let stack = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(alignment: .leading, spacing: 10))
            : AnyLayout(HStackLayout(spacing: 12))
        return stack {
            Button { Task { await model.play() } } label: {
                Label(model.playing ? localized("Pause") : page.playLabel,
                      systemImage: model.playing ? "pause.fill" : "play.fill")
                    .frame(minWidth: 120)
            }
            .buttonStyle(.borderedProminent)
            .controlSize(.large)
            .disabled(!model.canPlay)
            .accessibilityIdentifier("book.play")
            Menu {
                Button { Task { await model.playFromStart() } } label: {
                    Label(BookWords.fromStart, systemImage: "backward.end")
                }
                .accessibilityIdentifier("book.fromStart")
                Button { Task { await model.markFinished(!page.finished) } } label: {
                    Label(page.finished ? BookWords.markUnfinished : BookWords.markFinished,
                          systemImage: page.finished ? "circle" : "checkmark.circle")
                }
                .accessibilityIdentifier("book.finished")
            } label: {
                Label("More", systemImage: "ellipsis.circle")
                    .labelStyle(.iconOnly)
                    .font(.title2)
                    .frame(minWidth: 44, minHeight: 44)
            }
            .disabled(!model.canPlay || app.offline)
            .accessibilityIdentifier("book.more")
            BookDownloadButton(model: model)
        }
    }

    @ViewBuilder private func rows(_ page: BookPage) -> some View {
        if page.partsLoading {
            ProgressView().frame(maxWidth: .infinity)
        } else if !page.rows.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
                Text(page.rowsTitle)
                    .font(.title3.bold())
                    .padding(.bottom, 6)
                    .accessibilityAddTraits(.isHeader)
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(page.rows) { row in rowView(row) }
                }
            }
            .accessibilityIdentifier("book.rows")
        }
    }

    private func rowView(_ row: BookRow) -> some View {
        // Read here so a row follows the place as it plays.
        _ = music.state
        let current = model.isPlaying(row)
        let playing = current && music.state.playing
        return Button { Task { await model.play(row) } } label: {
            HStack(alignment: .center, spacing: 12) {
                Group {
                    if current {
                        Image(systemName: playing ? "speaker.wave.2.fill" : "speaker.fill")
                            .foregroundStyle(Color.accentColor)
                    } else if row.heard {
                        Image(systemName: "checkmark.circle.fill").foregroundStyle(.secondary)
                    } else {
                        Text(String(row.position + 1)).foregroundStyle(.secondary)
                    }
                }
                .monospacedDigit()
                .frame(minWidth: 28, alignment: .trailing)
                VStack(alignment: .leading, spacing: 4) {
                    Text(row.title)
                        .foregroundStyle(current ? Color.accentColor : .primary)
                        .lineLimit(typeSize.isAccessibilitySize ? 4 : 2)
                    if row.kind == .part, row.fraction > 0, !row.heard {
                        ProgressView(value: row.fraction).frame(maxWidth: 160)
                    }
                }
                Spacer(minLength: 8)
                Text(row.duration).monospacedDigit().foregroundStyle(.secondary)
            }
            .padding(.vertical, 10)
            .padding(.horizontal, 8)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .overlay(alignment: .bottom) { Divider().padding(.leading, 48) }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(current
            ? (playing ? localized("\(row.spoken), playing") : localized("\(row.spoken), paused"))
            : row.spoken)
        .accessibilityValue(row.heard ? Text("Heard") : Text(verbatim: ""))
        .accessibilityHint(current ? (playing ? localized("Pauses") : localized("Plays on"))
            : localized("Plays the book from here"))
        .accessibilityAddTraits(.isButton)
        .accessibilityIdentifier("book.row.\(row.id)")
    }
}

/// A book's Download button, as its parts' downloads are: Download book,
/// where it is with a bar, Downloaded (a menu to delete it), or why a part
/// stopped with Try again.
struct BookDownloadButton: View {
    @ObservedObject var model: BookModel

    var body: some View {
        if let state = model.downloadButton {
            switch state {
            case .download:
                Button { Task { await model.download() } } label: {
                    Label(BookWords.downloadBook, systemImage: "arrow.down.circle")
                }
                .accessibilityIdentifier("book.download")
            case .progress(let status, let fraction):
                Menu {
                    Button(DownloadWords.cancel, role: .destructive) { model.removeDownload() }
                } label: {
                    HStack(spacing: 6) {
                        ProgressView(value: fraction).frame(width: 44)
                        Text(status).lineLimit(1)
                    }
                }
                .menuStyle(.button)
                .accessibilityLabel(status)
                .accessibilityIdentifier("book.downloading")
            case .downloaded:
                Menu {
                    Button(DownloadWords.delete, role: .destructive) { model.removeDownload() }
                } label: {
                    Label(DownloadWords.downloaded, systemImage: "checkmark.circle.fill")
                }
                .menuStyle(.button)
                .accessibilityIdentifier("book.downloaded")
            case .failed(let why):
                Menu {
                    Button(DownloadWords.tryAgain) { model.retryDownload() }
                    Button(DownloadWords.delete, role: .destructive) { model.removeDownload() }
                } label: {
                    Label(DownloadWords.tryAgain, systemImage: "exclamationmark.arrow.circlepath")
                }
                .menuStyle(.button)
                .accessibilityLabel(Text(verbatim: "\(why). \(DownloadWords.tryAgain)"))
                .accessibilityIdentifier("book.downloadFailed")
            }
        }
    }
}

/// Now Playing for an audiobook (docs/APPLE.md, Audiobooks): the cover,
/// the chapter playing with the book (a link to its page) and its authors,
/// a scrubber over the chapter with the book's time left, previous and
/// next chapter, back 15 and forward 30 seconds, Play/Pause, then Speed,
/// Chapters and AirPlay.
struct BookPlayerView: View {
    let app: AppModel
    @ObservedObject var music: MusicPlayback
    @ObservedObject var progress: MusicProgress
    var close: (() -> Void)?
    @Environment(\.dynamicTypeSize) private var typeSize
    @State private var chaptersShown = false

    init(app: AppModel, close: (() -> Void)?) {
        self.app = app
        music = app.music
        progress = app.music.progress
        self.close = close
    }

    var body: some View {
        let page = NowPlayingModel(music.state)
        let book = BookPlaying(music.state, positionMs: progress.positionMs)
        VStack(spacing: 20) {
            art(page)
            heading(page, book)
            BookScrubber(music: music, progress: progress, book: book)
            controls(page)
            extras(book)
        }
        .sheet(isPresented: $chaptersShown) {
            NavigationStack {
                BookChaptersList(music: music, progress: progress) { chaptersShown = false }
            }
            .presentationDetents([.medium, .large])
        }
    }

    private func art(_ page: NowPlayingModel) -> some View {
        let side: CGFloat = typeSize.isAccessibilitySize ? 200 : 300
        return ServerImage(app: app, paths: page.artPath.map { [$0] } ?? [], width: side, symbol: "book",
                           limit: 600)
            .frame(width: side, height: side)
            .clipShape(RoundedRectangle(cornerRadius: 12))
            .shadow(radius: 8, y: 3)
            .accessibilityHidden(true)
    }

    private func heading(_ page: NowPlayingModel, _ book: BookPlaying) -> some View {
        VStack(spacing: 4) {
            Text(book.title)
                .font(.title2.bold())
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
                .accessibilityIdentifier("book.nowPlaying.chapter")
            if let id = page.bookId {
                Button(page.title) {
                    close?()
                    app.shell.open(.book(id))
                }
                .buttonStyle(.plain)
                .font(.title3)
                .foregroundStyle(Color.accentColor)
                .multilineTextAlignment(.center)
                .accessibilityHint("Opens its page")
                .accessibilityIdentifier("book.nowPlaying.book")
            }
            if let artist = page.artist {
                Text(artist).foregroundStyle(.secondary).multilineTextAlignment(.center)
            }
            if !book.place.isEmpty {
                Text(book.place).font(.footnote).foregroundStyle(.secondary)
            }
            if let error = page.error {
                Text(error)
                    .foregroundStyle(.red)
                    .multilineTextAlignment(.center)
                    .accessibilityIdentifier("music.nowPlaying.error")
            }
        }
    }

    private func controls(_ page: NowPlayingModel) -> some View {
        HStack(spacing: typeSize.isAccessibilitySize ? 12 : 22) {
            Button { music.previous() } label: {
                Image(systemName: "backward.end.fill").font(.title2)
            }
            .accessibilityLabel(BookWords.previousChapter)
            .accessibilityIdentifier("book.previous")
            Button { music.skip(seconds: -MusicPlayback.bookBack) } label: {
                Image(systemName: "gobackward.15").font(.title)
            }
            .accessibilityLabel(BookWords.back(MusicPlayback.bookBack))
            .accessibilityIdentifier("book.back")
            Button { music.toggle() } label: {
                ZStack {
                    if page.loading {
                        ProgressView().controlSize(.large)
                    } else {
                        Image(systemName: page.playing ? "pause.circle.fill" : "play.circle.fill")
                            .font(.system(size: 64))
                    }
                }
                .frame(width: 72, height: 72)
            }
            .accessibilityLabel(page.playing ? Text("Pause") : Text("Play"))
            .accessibilityIdentifier("music.toggle")
            Button { music.skip(seconds: MusicPlayback.bookForward) } label: {
                Image(systemName: "goforward.30").font(.title)
            }
            .accessibilityLabel(BookWords.forward(MusicPlayback.bookForward))
            .accessibilityIdentifier("book.forward")
            Button { music.next() } label: {
                Image(systemName: "forward.end.fill").font(.title2)
            }
            .disabled(!page.hasNext)
            .accessibilityLabel(BookWords.nextChapter)
            .accessibilityIdentifier("book.next")
        }
        .buttonStyle(.plain)
        .foregroundStyle(.primary)
    }

    /// Speed, Chapters and AirPlay; under each other when the text is large.
    private func extras(_ book: BookPlaying) -> some View {
        let stack = typeSize.isAccessibilitySize ? AnyLayout(VStackLayout(spacing: 12))
            : AnyLayout(HStackLayout(spacing: 20))
        return stack {
            Menu {
                Picker(BookWords.speed, selection: Binding(get: { music.state.speed },
                                                           set: { app.setBookSpeed($0) })) {
                    ForEach(MusicPlayback.speeds, id: \.self) { speed in
                        Text(BookWords.speedLabel(speed)).tag(speed)
                    }
                }
            } label: {
                Label(BookWords.speedLabel(music.state.speed), systemImage: "gauge.with.dots.needle.67percent")
            }
            .menuStyle(.button)
            .accessibilityLabel(BookWords.speedSpoken(music.state.speed))
            .accessibilityIdentifier("book.speed")
            if book.entries.count > 1 {
                Button { chaptersShown = true } label: {
                    Label(book.entriesAreChapters ? BookWords.chapters : BookWords.parts, systemImage: "list.bullet")
                }
                .buttonStyle(.bordered)
                .accessibilityIdentifier("book.chapters")
            }
            RoutePicker(video: false, id: "music.airplay")
        }
    }
}

/// The scrubber of a book: over the chapter playing (a part with chapters),
/// else the part, with the time played and left in it, and the book's time
/// left at its speed. VoiceOver moves it 30 s at a time.
private struct BookScrubber: View {
    let music: MusicPlayback
    @ObservedObject var progress: MusicProgress
    let book: BookPlaying
    @State private var dragging: Double?

    var body: some View {
        let span = max(book.durationMs, 1)
        let at = Double(min(max(progress.positionMs - book.startMs, 0), span))
        let shown = dragging ?? at
        VStack(spacing: 4) {
            Slider(value: Binding(get: { shown }, set: { dragging = $0 }), in: 0...Double(span)) { editing in
                guard !editing, let target = dragging else { return }
                music.seek(toMs: book.startMs + Int(target))
                dragging = nil
            }
            .disabled(book.durationMs <= 0)
            .accessibilityLabel("Position")
            .accessibilityValue(NowPlayingModel.spokenTime(Int(shown), book.durationMs))
            .accessibilityAdjustableAction { direction in
                switch direction {
                case .increment: music.skip(seconds: MusicPlayback.bookForward)
                case .decrement: music.skip(seconds: -MusicPlayback.bookBack)
                @unknown default: break
                }
            }
            .accessibilityIdentifier("music.scrubber")
            HStack {
                Text(NowPlayingModel.elapsed(Int(shown)))
                Spacer()
                Text(book.bookLeft).accessibilityIdentifier("book.left")
                Spacer()
                Text(NowPlayingModel.left(Int(shown), book.durationMs))
            }
            .font(.caption.monospacedDigit())
            .foregroundStyle(.secondary)
        }
    }
}

/// The chapters of the part playing (else the book's parts), the one
/// playing marked; a tap goes to its start.
private struct BookChaptersList: View {
    @ObservedObject var music: MusicPlayback
    @ObservedObject var progress: MusicProgress
    let close: () -> Void

    var body: some View {
        let book = BookPlaying(music.state, positionMs: progress.positionMs)
        List(book.entries) { entry in
            Button {
                switch entry.kind {
                case .chapter: music.jumpToChapter(entry.position)
                case .part: music.jump(to: entry.position)
                }
                music.play()
                close()
            } label: {
                HStack {
                    Text(entry.title).foregroundStyle(entry.current ? Color.accentColor : .primary)
                    Spacer(minLength: 8)
                    Text(entry.duration).monospacedDigit().foregroundStyle(.secondary)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityAddTraits(entry.current ? [.isButton, .isSelected] : .isButton)
            .accessibilityIdentifier("book.chapter.\(entry.id)")
        }
        .navigationTitle(book.entriesAreChapters ? BookWords.chapters : BookWords.parts)
        #if os(iOS)
        .navigationBarTitleDisplayMode(.inline)
        #endif
        .toolbar {
            ToolbarItem(placement: .confirmationAction) { Button("Done", action: close) }
        }
    }
}
