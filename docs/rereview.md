# Regression results for 8f77d80

These release test failures were recorded before their corresponding fixes. The final three cases came from follow-up checks during implementation. The context and decode tests used test-only instrumentation. The section and notice tests use stored ZIP entries so they reach layout without triggering the compression ratio guard.

### a10_odf_page_writing_mode_short_rl

~~~text
assertion `left == right` failed
  left: None
 right: Some(true)
~~~

### a12_main_part_from_package_rels

~~~text
assertion failed: r.is_ok()
~~~

### a1_rtl_runs_split_by_plain_space_keep_word_order

~~~text
assertion `left == right` failed: w:rtl isolation changed the order of the Arabic words
  left: "Name: دمحأأ ييلع"
 right: "Name: ييلع دمحأأ"
~~~

### a2_based_on_chain_does_not_toggle_bold

~~~text
style based on a bold style that also sets bold renders NOT bold
~~~

### a3_letterhead_header_image_keeps_body

~~~text
body lost behind a letterhead header
~~~

### a4_typical_word_markup_40_pages_not_truncated

~~~text
document of 46 pages truncated
~~~

### a5_one_bad_paragraph_drops_rest_of_document

~~~text
content after one bad paragraph was dropped
~~~

### a5b_one_long_paragraph_drops_rest_of_document

~~~text
content after one long paragraph was dropped
~~~

### a6_uppercase_rels_extension_hides_attached_template

~~~text
external template not reported
~~~

### a6b_includepicture_field_not_reported

~~~text
field-based external fetch not reported
~~~

### a8_kashida_variants

~~~text
assertion failed: bad.is_empty()
~~~

### alternate_and_groups

~~~text
assertion `left == right` failed
  left: "A"
 right: "fallbackAB"
~~~

### caret_type

~~~text
assertion failed: std::any::type_name_of_val(&pp[0].hit(0., 0.)).ends_with("Caret")
~~~

### cdata_doctype

~~~text
called `Result::unwrap()` on an `Err` value: "DTD disabled"
~~~

### complex_digits

~~~text
assertion failed: pp[0].lines[0].line.glyphs.iter().all(|g|
        g.size == 24. && g.font == Font::resolve("", true, false))
~~~

### damaged_blob_once

~~~text
assertion `left == right` failed
  left: 128
 right: 1
~~~

### embedding_resumes_after_break

~~~text
assertion `left == right` failed
  left: "10 20"
 right: "20 10"
~~~

### empty_metrics

~~~text
assertion failed: nosos_text::measure("", &[], Options::default()).unwrap().metrics.ascent > 0.
~~~

### fields

~~~text
assertion `left == right` failed
  left: 0
 right: 2
~~~

### first_indent_wrap

~~~text
right edge 664.5996
~~~

### fold_variants

~~~text
assertion `left == right` failed
  left: "ىةیک"
 right: "يهيك"
~~~

### header_link

~~~text
assertion failed: pp[0].items.iter().any(|i|
        matches!(i,Item::Link(_,url) if &**url=="https://example.test/"))
~~~

### header_once

~~~text
assertion `left == right` failed
  left: "X\nX\nY\nbody\n"
 right: "X\nbody\n"
~~~

### inherit_number

~~~text
assertion `left == right` failed
  left: ""
 right: "7"
~~~

### localized_notice

~~~text
assertion failed: pp[0].lines.iter().any(|l| l.bounds.y < 24.) &&
    pp[0].text.contains("المستند")
~~~

### mirrored_border

~~~text
assertion failed: rows[0][0].sides[1].is_some()
~~~

### missing_fallback

~~~text
assertion failed: parse(&doc("<mc:AlternateContent><mc:Choice/></mc:AlternateContent>")).unwrap().truncated
~~~

### normalized_search

~~~text
assertion `left == right` failed
  left: 2
 right: 1
~~~

### note_order

~~~text
"[1] note\nbody[1]\n"
~~~

### odf_grid

~~~text
assertion `left == right` failed
  left: (false, None)
 right: (true, Some(40.0))
~~~

### odf_inventory

~~~text
assertion `left == right` failed
  left: 0
 right: 3
~~~

### odt_work

~~~text
called `Result::unwrap()` on an `Err` value: "document work limit"
~~~

### oversized_preview

~~~text
assertion failed: cache.get(k).is_some()
~~~

### physical_alignment

~~~text
assertion `left == right` failed
  left: 523.51196
 right: 72.0
~~~

### physical_odf

~~~text
assertion failed: pp[0].lines[0].bounds.x < 100.
~~~

### preserve_section

~~~text
assertion `left == right` failed
  left: (true, None, 612.0)
 right: (true, Some(true), 500.0)
~~~

### registered_weight

~~~text
assertion `left == right` failed
  left: Font(17)
 right: Font(16)
~~~

### registry::same_face

~~~text
assertion `left == right` failed
  left: Font(26)
 right: Font(27)
~~~

### rewind_width

~~~text
assertion `left == right` failed
  left: 0..0
 right: 0..2
~~~

### short_context

~~~text
unbounded post-context
~~~

### tall_header

~~~text
assertion failed: pp[0].text.contains("body")
~~~

### Session and request queue

The compile checks for host truncation and replacement of stale work reported the following errors.

~~~text
error[E0609]: no field `truncated` on type `Session`
error[E0433]: cannot find type `Requests` in this scope
~~~

### empty_choice_payload

~~~text
assertion `left == right` failed
  left: "\n"
 right: "F\n"
~~~

### discarded_drawing_is_visible

~~~text
assertion failed: pp[0].truncated
~~~

### table_paragraph_character_toggles

~~~text
assertion `left == right` failed
  left: (true, false, false, false)
 right: (false, true, true, false)
~~~

# Third review of d191947

Two reviews of d191947 asked for fixes. Each item below has a test in
`nosos-render/tests/third_review.rs` that was written first and recorded
failing on d191947. The output quoted is from those runs. Fixtures use
`example.test`.

## Decisions

**Word order in right-to-left paragraphs.** The two reviews disagreed, and
both were right about what they had tested. Numbers inside `w:rtl` runs were
already correct (`b1_rtl_paragraph_numbers_inside_rtl_runs_stay_intact` passed
before the fix). Digits and Latin words in runs of their own, which is how
Word writes them, reversed the clause. An embedding is now opened only for a
run whose direction differs from the paragraph:

- a `w:rtl` run in a left-to-right paragraph, as before;
- in a right-to-left paragraph that has `w:rtl` runs, a stretch of runs
  without it that holds Latin letters or digits and no right-to-left letter.
  Word resolves punctuation by the direction of its run, so "50%" keeps the
  sign on the right. The plain algorithm would give "%50".

Text with no directed run at all (ODF, plain strings) follows plain UAX #9.

**Trailing space in a `w:rtl` run of a left-to-right paragraph.** Kept as it
was: `عربي ` + `English` draws the space at the left end of the Arabic run.
Word resolves a space by the direction of its own run, and this is what Word
shows. Plain UAX #9 without the run property gives a space between the words;
the test `b1_ltr_paragraph_rtl_run_space_follows_word` pins both results side
by side. This rests on knowledge of Word, not on a comparison against Word in
this round.

**Explicit marks inside a run** (U+202A to U+202E, U+2066 to U+2069) are kept
when balanced and closed at the end of the run. A closing mark with nothing of
its own to close becomes a boundary neutral.

**Parser bounds.** The work limit is 20,000,000 (was 2,000,000). A node costs
8 (was 32), drawings and notes are charged for the subtree they search, and
applying a style or a numbering definition is charged per property and
attribute, which is the one place a small file multiplies work. The prefix
kept from an oversized part is now bounded by nodes (under the strict parser's
300,000) and 48 MB of estimated storage (was 24 MB). The old bound cut an
ordinary 4,000-paragraph report before the work limit was ever reached.

**Layout bounds.** 350,000 glyphs and rows placed, as before. New: 700,000
shaped, so that clipped headers and notes are charged; 32,000 glyphs on a
page before text continues on the next; 256 floating drawings and 1,024
pictures on a page; four page areas of decoded pictures on a page; indents
leave 36 pt of column and outdents stop at the page edge; a line is at least
0.8 of its largest font size.

**Render bounds.** Separate allowances for shapes, bitmaps and glyphs, so
drawings cannot starve the text. Items outside the page are skipped before any
path or decode work. When an allowance is spent the remaining items of that
kind are left out. The page is still returned.

## API

Additive only. `nosos_render::render_with(page, scale, &AtomicBool)` returns
`Err("cancelled")` once the flag is set; `render` is unchanged. The viewer
uses it to abandon a page whose scale has been replaced.

Behaviour that hosts may notice:

- `Document::external` lists more (fields, ODF references).
- A table wider than 64 columns and a list label over 4,096 bytes set
  `truncated` and keep the document. They used to fail or end the body.
- Documents that were truncated near page 79 are now complete.

## Timings

Release build, one run each, on a machine shared with other builds.

| Reproduction | Before | After |
| --- | --- | --- |
| 600 sections sharing a 120 KB Arabic header, layout | 116 s | 0.64 s |
| 5 sections, 130 KB header behind a 500 pt indent, layout | 30.3 s | 0.18 s |
| 20,000 anchored placeholders, render at scale 2 | 86.4 s | 0.04 s |
| One 3000 x 3000 picture, 128 full-page blits at scale 2 | 5.9 s | under 4 s test bound; blits capped at three page areas |
| 306,000 glyphs at 144 pt on one page, render | 22.0 s | 0.07 s |
| same, parse and layout | 2.85 s | 0.99 s |
| 4 pt text on 1 pt lines, layout / render a page | 1.60 s / 1.14 s | 0.87 s / 0.26 s |
| 40 justified 60,000-letter Arabic paragraphs, layout | 2.40 s | 1.77 s |
| Typical 4,000-paragraph document | cut at paragraph 1,955 | complete, 160 pages |

Still at about two seconds: 50 footnotes of 60,000 letters each lay out in
2.1 s, and the full 350,000-glyph justified body in 1.8 s. Shaping plans are
now cached per paragraph, which removed roughly half of the per-letter cost.

## Recorded failures

### b1_rtl_paragraph_split_plain_runs_keep_clause_order

~~~text
"السعر 100 ريال": got " رعسلا100لاير ", want "لاير 100 رعسلا"
"مرحبا Word عالم": got " ابحرمWordملاع ", want "ملاع Word ابحرم"
"الفقرة (3) أعلاه": got "( ةرقفلا3هالعأ )", want "هالعأ )3( ةرقفلا"
"بتاريخ 14/12/2026 تم": got " خيراتب14/12/2026مت ", want "مت 14/12/2026 خيراتب"
"من 10 إلى 20 يوما": got " نم10 ىلإ 20اموي ", want "اموي 20 ىلإ 10 نم"
~~~

### b1_docx_price_clause_reads_from_the_right

~~~text
  left: " رعسلا100لاير "
 right: "لاير 100 رعسلا"
~~~

### b1_literal_bidi_controls_do_not_escape_their_run

~~~text
  left: "def cba"
 right: "cba def"
~~~

### h2_shared_header_is_flowed_once_across_sections

~~~text
60 sections sharing one header took 46.4271834s
~~~

### h2_narrow_header_is_bounded_and_stays_on_the_page

~~~text
narrow header took 10.1049178s
~~~

### h2_reflow_for_every_section_width_is_charged

~~~text
200 section widths took 142.4628443s
~~~

### f3_floats_are_capped_on_a_page

~~~text
16923 floating placeholders on one page
~~~

### f3_floats_are_clipped_to_the_page

~~~text
placeholder extends past the page: Rect { x: 236.22047, y: 236.22047, w: 1024.0, h: 1024.0 }
~~~

### f3_repeated_anchored_image_is_bounded_by_area

~~~text
128 page areas of pictures on one page
~~~

### f3_render_bounds_repeated_blits

~~~text
128 full-page blits took 5.9479362s
~~~

### f3_render_bounds_placeholders

~~~text
20000 placeholders took 67.1958332s
~~~

### f3_render_can_be_cancelled

~~~text
error[E0425]: cannot find function `render_with` in crate `nosos_render`
~~~

### d4_exact_line_height_has_a_floor

~~~text
144 pt text on a 1 pt line
~~~

### d4_negative_indents_are_clamped_to_the_page

~~~text
line outside the page: Rect { x: -1928.0, y: 72.0, w: 4450.412, h: 19.8 }
~~~

### d4_single_page_of_huge_glyphs_is_bounded

~~~text
314783 glyphs on one page
~~~

### d4_tiny_text_pages_have_a_glyph_cap

~~~text
90882 glyphs on one page
~~~

### d4_render_culls_and_bounds_host_glyph_lists

~~~text
off-page glyphs took 3.0750921s
~~~

### t5_typical_4000_paragraph_document_is_complete

~~~text
parser truncated an ordinary document
~~~

### e6_padded_field_instruction_is_read

~~~text
  left: []
 right: ["https://example.test/p.png"]
~~~

### e6_switches_before_the_target_do_not_hide_it

~~~text
  left: []
 right: ["https://example.test/x"]
~~~

### e6_every_fetching_field_is_listed

~~~text
  left: []
 right: ["\\\\example.test\\share\\book.xlsx"]
~~~

### e6_nested_fields_are_read

~~~text
  left: []
 right: ["https://example.test/nested.png"]
~~~

### e6_odf_references_are_inventoried

~~~text
  left: []
 right: ["/srv/example/object", "Pictures/../../outside.png", "http://example.test/fill.png", "https://example.test/applet", "https://example.test/ole", "https://example.test/page.png", "https://example.test/plugin", "https://example.test/s.js"]
~~~

### m_table_wider_than_the_column_limit_is_clamped

~~~text
one wide table must not reject the document: "column limit"
~~~

### m_long_list_marker_does_not_end_the_body

~~~text
"•  item" missing from "BEFORE\nDocument truncated · تم اقتطاع المستند\n"
~~~

### m_urdu_is_recognised_in_every_spelling

~~~text
w:bidi="UR-PK": 21 kashidas
w:bidi="ur_PK": 21 kashidas
w:val="UR-PK": 21 kashidas
w:val="en-US" w:bidi="Ur": 21 kashidas
ODF fo:language="ur" style:language-complex="ur": 19 kashidas
ODF fo:language="en" fo:country="US" style:language-complex="UR" style:country-complex="PK": 19 kashidas
ODF fo:language="ur": 19 kashidas
~~~

### l_rtl_first_line_indent_stays_inside_the_margin

~~~text
first line starts at 0
~~~

### l_line_elided_to_the_ellipsis_keeps_its_metrics

~~~text
ellipsis line has no height: Metrics { ascent: 0.0, descent: 0.0, line_gap: 0.0, baseline: 0.0, underline: 0.0, underline_thickness: 0.0 }
~~~

### l_document_default_bold_survives_a_table_and_paragraph_style

~~~text
default bold toggled off by a paragraph style
~~~

### l_start_and_end_table_borders_are_drawn

~~~text
  left: [None, None, None, None]
 right: [None, Some([0, 0, 255]), None, Some([255, 0, 0])]
~~~

## Earlier tests that changed

- `odt_work` reaches the work limit through a costly style. 24,000 plain
  header paragraphs no longer come near it.
- `style_parts_are_bounded` uses 320,000 elements to reach the node bound.
- `a11_hostile_parse_time_bounded` showed a real cost once its header was no
  longer cut by the parser: every page walked 30,000 header paragraphs for
  floating drawings. The walk is now done once per header (2.5 s to 0.35 s).

Before and after pictures are in `docs/review3`.

# Review of the third-review fixes (PR #1)

Two reviews of `a66b5b0` asked for ten changes. They are made here. By the
owner's order nothing was built or run on the development machine for this
round: the code and the tests were written as source, and the CI run of the
pull request is the only record of the tests. No failing-before output and no
screenshots were captured, and the memory figure below is printed by the CI
run, not measured locally.

## Changes

1. **Partial renders are reported.** `nosos_render::render_checked` returns
   `Rendered { pixmap, partial }`. An item that does not fit the allowance for
   its kind is left out on its own and the allowance stays for the items after
   it. A picture that is left out gets a placeholder. The picture allowance is
   now a little over four page areas, the limit layout applies, and the glyph
   allowance covers the 32,000 glyphs layout puts on a page at any scale, so a
   page that passed layout is not cut. The viewer shows "Part of this page
   couldn't be shown" / "تعذّر عرض جزء من هذه الصفحة" on a partial page.
   `render` and `render_with` keep their signatures and drop the report.
2. **One memory budget for the XML parts.** The main part has 48 MiB and
   shares 64 MiB with the style, settings, numbering and relationship parts
   that stay parsed beside it. A part read on its own has 16 MiB.
   Relationship parts are bounded as well. The estimate now counts what the
   strict parser reserves: an attribute record for every `=`, a node record
   for every `<` in a comment, and the namespace scope an element copies when
   it declares a namespace. The cut is made in front of the token that does
   not fit, because one text or comment can be a whole part.
3. **Scrolling cancels stale renders.** The viewer reports the visible part
   of the page list. Queued full-size requests outside it are dropped and the
   page on the worker is abandoned, except one page on each side.
4. **The shared header cache key holds the margin room on each side.**
5. **The language is resolved for each run.** `Style::language` carries it,
   shaping runs are split by it, and a word in an Urdu run is not a kashida
   candidate whatever the paragraph default is.
6. **A plain run is judged on its own text.** `ltr_runs` splits at run
   boundaries and drops only the runs that hold right-to-left letters. The
   rule is switched on by `Options::directed_runs`, which the DOCX reader sets
   and the ODF reader does not, in place of "some run is right-to-left".
7. **Typed directional marks end with their run.**
8. **Every ODF hyperlink is listed,** rendered or not, and `external` holds
   each target once.
9. **Field inventory.** The value of a switch is listed only when the switch
   names a file. The result of a `fldSimple` inside the instruction of a
   complex field is an argument of the outer field.
10. **The bidi tests are compatibility expectations.** Their comments say so:
    they follow ECMA-376 Part 1, 17.3.2.30 and UAX #9, and no reference render
    from Word has been captured. Coverage is extended to adjacent punctuation,
    brackets, percent and currency signs, and runs split by formatting.

Two decisions beyond the letter of the list:

- A number takes the signs written directly against it when they are in
  another plain run ("50" then "%"). Without this, making the sign bold would
  move it to the other side of the number.
- Spans of one source run are one run for item 7. The reader splits a run
  into spans by script, and a mark typed in a run must last to the end of
  that run, not to the first change of script. `Style::run` carries the run.

## API

Additions only. Code that builds these structs with every field written out
needs the new fields; code that uses `..Default::default()` is unaffected.

- `nosos_text::Style::language: Option<&'static str>` and `Style::run: u32`.
- `nosos_text::Options::directed_runs: bool`, default `false`.
- `nosos_core::Document::directed_runs: bool`, set by `parse`.
- `nosos_render::render_checked`, `nosos_render::Rendered`,
  `nosos_render::PARTIAL_NOTICE`.
- `nosos_slint::Session::partial(page, scale)`.
- `DocumentViewer` and `ViewerWindow` gain the callbacks `partial` and
  `scrolled`.

Behaviour that hosts can see: `Document::external` no longer repeats a
target; a direct caller of `nosos_text::layout` gets the plain bidirectional
algorithm in a right-to-left paragraph unless it sets `directed_runs`; a
picture over the render allowance is now a placeholder where it used to be
left blank.

## Tests

| Item | Tests |
| --- | --- |
| 1 | `r1_omitted_content_is_reported_at_every_scale`, `r1_one_oversized_picture_does_not_blank_the_rest`, `f3_render_bounds_repeated_blits`, `f3_repeated_anchored_image_is_bounded_by_area`, `d4_tiny_text_pages_have_a_glyph_cap`, `partial_render_reaches_the_session`, `partial_notice_is_in_the_viewer` |
| 2 | `parts_share_one_memory_budget` (`nosos-core/tests/memory.rs`) |
| 3 | `scrolling_drops_renders_outside_the_view`, `visible_pages_follow_the_scroll_position` |
| 4 | `h4_shared_header_follows_each_section_margin` |
| 5 | `u5_run_language_overrides_the_paragraph_default` |
| 6 | `b6_plain_number_run_does_not_depend_on_other_runs`, `b1_rtl_paragraph_split_plain_runs_keep_clause_order` |
| 7 | `b7_typed_override_ends_with_its_run` |
| 8 | `e8_odf_links_are_listed_wherever_they_are` |
| 9 | `e9_switch_values_are_not_addresses`, `e9_simple_field_result_inside_an_instruction_is_read` |
| 10 | `b10_split_formatting_runs_read_like_one_run`, `b10_punctuation_beside_a_plain_run_stays_with_the_arabic`, renamed `b1_ltr_paragraph_rtl_run_space_follows_its_run` |

The memory test prints its peak for each hostile package to the test log
(`memory: ...`) and fails at 160 MiB. The first CI run of this round, on
Linux, printed:

~~~text
memory: 64 attributes an element: peak 126.7 MB over a 31.5 MB package, parse Ok(true)
memory: text of equals signs: peak 39.5 MB over a 31.5 MB package, parse Ok(true)
memory: comment of angle brackets: peak 39.5 MB over a 31.5 MB package, parse Ok(true)
memory: deep namespace scope: peak 59.6 MB over a 31.3 MB package, parse Ok(true)
~~~

The peak includes the 31.5 MB of unpacked parts. No figure from before the
change was measured.

# Second review of PR #1 (round 5)

Two reviews of `518132a` asked for eleven changes. As in the round before,
nothing was built or run on the development machine: the CI run of the pull
request is the only record of the tests, and the viewer was not opened.

## Changes

1. **A sound picture over the decoder limit is reported.** A picture that
   needs more than 48 MiB to decode used to be treated as damaged. It is now
   a placeholder on a partial page.
2. **A picture too large to decode costs nothing.** The size check comes
   before the decode allowance is charged, so a 5000 by 6000 picture no
   longer blocks the pictures after it.
3. **One total for every parsed part alive at a time.** The package
   relationships are read and dropped before the main part. The notes, the
   comments, the headers and the other relationship parts are read one at a
   time from what the held parts left of the 64 MiB plus an 8 MiB reserve
   inside it, never more than 16 MiB. The held parts (body, styles, settings,
   numbering, main relationships) have 56 MiB between them.
4. **The connection string of a DATABASE field is listed** (`\c`), as the
   data file (`\d`) is.
5. **The warning is part of the viewer, not of the page.** It is a bar above
   the page list, shown while a page in view is drawn with part of it left
   out. It does not scroll, covers nothing, and wraps instead of eliding.
6. **The warning belongs to the raster on screen.** Each cached raster keeps
   its own flag. While a page is drawn at a new zoom the old raster stands
   in, and the warning is that raster's. A small page in the rail that is
   partial carries a mark.
7. **A `w:r` is one run whatever it holds.** `Format::run` numbers the source
   run, and neighbouring `Run`s with the same number are one run for the
   text layout: a typed override lasts to the end of the `w:r`, and a plain
   run is judged as a whole.
8. **Scrolling cannot leave a visible page blank.** The view passes its page
   gap to the host, so it is defined once. Every page whose render is dropped
   is marked changed: if the list still shows it, it asks to be drawn again.
9. **`render` and `render_with` are deprecated** in favour of
   `render_checked`. Their signatures are unchanged.
10. **`ViewerWindow` has `rtl`.** The application sets it from `--lang`, the
    locale variables, or the desktop language on Windows, and stays Arabic
    when none of them says otherwise. `zoom` is exposed as well.
11. **Tests.** `f3_render_bounds_repeated_blits` asserts that four copies are
    drawn and visible, and that the copies left out are marked over them.
    `nosos/tests/partial.rs` drives the real window through the software
    renderer: the warning appears, is drawn, has the text of each language,
    stays while the page is scrolled inside the view, goes when the page is
    out of view, comes back, holds through a zoom change, and survives
    scrolling away from a page whose render was dropped.

## API

- `nosos_core::Format::run: u32` (new field; zero by default).
- `nosos_render::render` and `render_with` are deprecated. A build that
  denies warnings must move to `render_checked` or allow the lint.
- `nosos_slint::Session::displayed_partial(page, scale, thumbnail)` and the
  re-export `nosos_slint::PARTIAL_NOTICE`.
- `ViewerWindow` gains `rtl`, `zoom`, `partial-notice` and `partial-text`.
  `DocumentViewer` gains `partial-notice` and `partial-text`.
- Changed since the round before, and not yet in any release: the viewer
  callback `partial` takes `(page, scale, thumbnail, version)` and `scrolled`
  takes `(top, height, scale, gap)`.

Behaviour that hosts can see: a DATABASE connection string is in
`Document::external`; a sound picture that cannot be decoded makes its page
partial; a body and styles that fill their share leave 8 MiB, not 16 MiB,
for each of the notes, comments and header parts.

Not changed: ODF text is still one run for each text node.

## Tests

| Item | Tests |
| --- | --- |
| 1 | `r5_sound_picture_over_the_decoder_limit_is_reported` |
| 2 | `r5_picture_too_large_to_decode_leaves_the_allowance_alone`, `oversized_picture_is_not_charged` |
| 3 | `parts_share_one_memory_budget`, case "with package relationships and notes" |
| 4 | `e9_database_connection_string_is_listed` |
| 5 | `partial_page_warning_follows_what_is_on_screen`, `warning_is_due_while_a_partial_page_is_in_view` |
| 6 | `warning_follows_the_raster_on_screen`, `partial_page_warning_follows_what_is_on_screen` |
| 7 | `b7_text_children_of_one_run_are_one_run` |
| 8 | `scrolling_drops_renders_outside_the_view`, `visible_pages_follow_the_scroll_position` |
| 9 | `f3_render_can_be_cancelled`, `r1_omitted_content_is_reported_at_every_scale` (the deprecated entry points still work) |
| 10 | `language_tags`, `partial_page_warning_follows_what_is_on_screen` |
| 11 | `f3_render_bounds_repeated_blits`, `partial_page_warning_follows_what_is_on_screen` |

# Third review of PR #1 (round 6)

Two reviews of `5a95858` asked for nine changes. Nothing was built or run on
the development machine; the CI run of the pull request is the test record.

## Changes

1. **The warning follows what is on screen.** `Session` records, for each
   page and each small page, whether the raster last handed to the view has
   part of the page left out: a cache hit, a stand-in at another scale, or
   nothing. The warning reads that record, so it outlives the cache entry of
   a page the view still shows.
2. **The warning has a place of its own.** The bar's area above the pages is
   always there and is only filled when there is something to say, so the
   pages do not move. The view reports the real viewport of the page list,
   and the gap between pages (half above a page, half under it) is no
   longer part of the page.
3. **The cancellation test proves the cancel and the re-render.** The render
   worker has a hidden probe (`Probe`, `Step`, `window_probed`) that records
   each request, start, abandonment and completion and can keep the worker
   waiting on one page. It does nothing unless a test asks.
4. **A picture the decoder turns away for its size is refunded.** A damaged
   picture stays charged.
5. **The mark on a small page has a label,** "Page 3 is incomplete" /
   "الصفحة 3 غير مكتملة", for assistive technology and as a tip under the
   pointer.
6. **The bar says "Part of a page in view couldn't be shown"** /
   "تعذّر عرض جزء من صفحة معروضة". `PARTIAL_NOTICE` is the same text.
7. **Locale precedence.** The first of `LC_ALL`, `LC_MESSAGES` and `LANG`
   that is set decides alone. `C` and `POSIX` give English. With no locale
   the Windows desktop language decides, and elsewhere the interface is
   English.
8. **The window test looks at the frame.** It checks the bounds of the bar,
   the pixels of its text, the side of the rail and its mark in both
   layouts, the rows where pages begin before and after the warning changes,
   and the height of the bar in a narrow window.
9. **`render` and `render_with` stay, deprecated.** They were in the crate
   before this pull request and the applications that pin it call them.

## API

- `nosos_render::PARTIAL_NOTICE` has new wording.
- `Session::displayed_partial(page, thumbnail)` lost its scale argument: it
  answers for the raster last handed out, whatever its scale.
- `ViewerWindow` and `DocumentViewer` gain the function `incomplete-text`.
- Hidden, for tests: `nosos_slint::Probe`, `Step`, `window_probed`.
- The application no longer defaults to Arabic without a locale. Off
  Windows it is English unless `--lang=ar` or the locale says Arabic.

## Tests

| Item | Tests |
| --- | --- |
| 1 | `warning_outlives_the_cache_entry`, `warning_holds_when_two_visible_rasters_exceed_the_cache`, `warning_follows_the_raster_on_screen`, `warning_is_due_while_a_partial_page_is_in_view` |
| 2 | `partial_page_warning_follows_what_is_on_screen` (pages stay put, both scroll directions), `visible_pages_follow_the_scroll_position` |
| 3 | `partial_page_warning_follows_what_is_on_screen` (started, abandoned, requested again, started again, completed at 1.5), `probe_is_inert_by_default` |
| 4 | `r6_picture_over_the_decoder_limit_is_refunded`, `picture_over_the_decoder_limit_is_refunded`, `charge_failed_decode` |
| 5, 6 | `partial_page_warning_follows_what_is_on_screen`, `partial_notice_is_in_the_viewer` |
| 7 | `language_precedence`, `language_tags` |
| 8 | `partial_page_warning_follows_what_is_on_screen` |

Not covered: the pixels of the Arabic text are not checked, because the
fonts of a CI runner are not known to hold Arabic. The tip under the pointer
is not exercised.

# Fourth review of PR #1 (round 7)

One review of `be968f5` said ship and one asked for one change before the
merge and seven small ones. Nothing was built, tested or run on the
development machine. The lock file was brought up to date with
`cargo update -w --offline`, which resolves versions and compiles nothing.

1. **The application is built with accessibility.** `nosos/Cargo.toml` turns
   on the `accessibility` feature of Slint, which brings in AccessKit, so the
   labels of the view reach screen readers. Eighteen crates are new in the
   lock file, all under MIT, Apache-2.0 or both: `accesskit`,
   `accesskit_atspi_common`, `accesskit_consumer`, `accesskit_ios`,
   `accesskit_macos`, `accesskit_unix`, `accesskit_windows`,
   `accesskit_winit` (Apache-2.0 only), `atspi`, `atspi-common`,
   `atspi-proxies`, `phf`, `phf_generator`, `phf_macros`, `phf_shared`,
   `zbus-lockstep`, `zbus-lockstep-macros` and `zbus_xml` (MIT only for the
   last seven). CI has no desktop session and does not inspect the tree a
   screen reader sees; `accessibility_is_compiled_in` checks only that the
   feature is on and the window backend is locked with AccessKit.
2. **One answer for the mark and its tip.** A small page has one property,
   `incomplete`, read by both. It reads the raster first and then asks the
   host, which answers from the record of what it handed out, not from the
   cache.
3. **No warning, nothing to read aloud.** The text of the bar has an empty
   accessible label while there is no warning.
4. **The test checks the first page has left the view** by looking at the
   rows from the top of the list to the second page.
5. **The narrow-window test checks the lines of the warning**: at least two,
   each whole, with the fill of the bar above, under and beside them.
6. **The refund test fails without the refund**: the last picture is 16
   million pixels, more than the 15,222,784 a charged first picture leaves.
7. **Arabic wording**: "تعذّر عرض جزء من إحدى الصفحات الظاهرة".
8. **The worker probe is behind the feature `test-probe`**, which only the
   tests of the application turn on. `Probe`, `Step`, `Record` and
   `window_probed` are not in the crate without it.

The window test now also moves the pointer onto the marked small page and
checks that the tip appears and goes.
