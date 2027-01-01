# Name music and audiobooks

Pley goes by the tags inside your files first, then by the names of your folders.
Copy these patterns, and check the tags when an album or a book comes out wrong.

## Music

```text
music/
└── The Lowlights/
    ├── artist.jpg
    ├── Night Ferry (2020)/
    │   ├── 01 - Lantern Song.flac
    │   ├── 02 - Low Water.flac
    │   └── cover.jpg
    └── Harbor Songs (2023)/
        ├── 1-01 Breakwater.flac
        └── 2-01 Undertow.flac
```

`2-01` is disc 2, track 1.

### Tags that matter

| Tag | What it decides |
|---|---|
| Album artist | Which artist the album is under |
| Album | Which tracks belong together |
| Title, track, disc | Each track's name and place |
| Date, genre | The album's year and genre |

For a compilation, set the album artist of every track to `Various Artists`.

### Albums on several discs

Keep all the discs in one folder, with names like `1-01` and `2-01`.

If each disc has its own folder, give every track the same album and album artist,
and its disc number. Otherwise each folder becomes an album. Put `cover.jpg` in
each disc's folder.

### Covers and pictures

Pley finds missing covers, genres and release dates by itself. A large library can
take an hour or more, and you can play everything meanwhile. Artists' pictures
need [a free fanart.tv key](metadata.md#get-artists-pictures).

Your own pictures come first: `cover.jpg` in the album's folder, and `artist.jpg`
in the artist's. For the artist's background, add `fanart.jpg`.

### What Recommended shows

A music library's **Recommended** tab goes by what you play. Only you see it, and
its picks change each day.

| Row | What's in it |
|---|---|
| Jump Back In | The albums and artists you played last |
| Rediscover | Albums you played a lot, then not for three months |
| Because You Played | Albums by artists like one you play lately. It goes by genres, so check those tags if the picks look odd |
| Not Played Yet | Albums you never played a song of |
| Recently Added Albums | The newest in the library |

A row shows once it has something in it.

## Audiobooks

Audiobooks need a library of their own, of the type **Audiobooks**. They play in
the web and desktop apps, on Android, on LG TVs and in Kodi.

```text
audiobooks/
└── Ada Marsh/
    ├── Low Water.m4b
    ├── The Glass Pier/
    │   ├── 01 - The Harbor.mp3
    │   ├── 02 - The Storm.mp3
    │   └── cover.jpg
    └── Harbor Lights/
        ├── Book 1 - The Salt Road (2016) {Jo Reed}/
        │   ├── 01 - Chapter 1.mp3
        │   └── 02 - Chapter 2.mp3
        └── Book 2 - The Tide Clock (2018) {Jo Reed}/
            ├── CD 1/
            └── CD 2/
```

- The first folder is the author. A folder between the author and the book, like
  `Harbor Lights`, is the series.
- An `.m4b` file is a book, with its chapters. Several in one folder with the same
  album tag are parts of one book.
- Keep any other book's files in a folder of their own. Files that share a folder
  become one book.
- `Book 1 -` is the place in the series, `(2016)` the year and `{Jo Reed}` the
  narrator. You can leave them out.

Pley finds missing summaries, years and covers by itself. Books tagged with an
Audible id also get their narrators, series and genres. To turn this off, use
**Settings → Metadata → Audiobook metadata**.

For your own cover, put `cover.jpg` in the book's folder. If an `.m4b` shares its
folder with other books, name the picture after it, like `Low Water.jpg`.

<details>
<summary>The tags Pley reads in audiobooks</summary>

Pley reads them in the book's first file, and takes the first tag it finds.

| For | Tags |
|---|---|
| Title | `album` |
| Authors | `album_artist`, `author`, `artist` |
| Narrators | `narrator`, `narrated_by`, `composer` |
| Series | `series`, `movementname`, or `grouping` like `Harbor Lights #2` |
| Place in the series | `series-part`, `movement`, `part` |
| Year, genre | `date`, `genre` |
| Summary | `description`, `synopsis`, `comment` |
| Audible id | `asin`, `audible_asin` |

Separate several authors or narrators with `;`, `&` or `/`.

</details>

## AI mixes

A mix is a music playlist made from up to five artists: *Make a mix* on a
music library. Pley picks their songs and those of the artists most like
them (the genres they share) from the libraries of whoever makes it, and
orders them itself. In Settings → Server → AI mixes, an administrator can
have an AI service choose, order and name them instead: any service with
OpenAI's chat API, such as OpenAI or OpenRouter, or one on your own
network such as Ollama (`http://localhost:11434/v1`) or LM Studio, with
the model to ask and its key (none for a local service without one).

The service is sent the titles, albums, artists and years of the songs it
may choose from, the words the mix is asked for with ("a long drive") and
the language to name it in: never files, addresses or accounts. It can
only choose songs from that list. Each mix is one request, which a paid
service may charge for. When it doesn't answer or its answer can't be
used, Pley makes the mix itself.

## If it doesn't work

- **An album is split in two.** Give all its tracks the same album and album
  artist.
- **An album is called CD 1.** The files in its disc folders have no album tag.
  Add it, with the album artist.
- **Several books became one.** Give each book its own folder.
- **A book has the wrong cover or summary.** Open it, choose **More actions → Fix
  match**, and search by title or Audible ASIN.
- **You changed tags, and nothing happens.** Scan the library. Fields [edited in
  Pley](metadata.md#edit-details) stay as they are.
