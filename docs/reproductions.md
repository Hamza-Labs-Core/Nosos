# Review reproductions on 6ae5abf

The 35 supplied tests produced 32 failures on Windows. Fourteen more pipeline tests reproduced additional problems. These are the original failure excerpts.

### combining_marks_do_not_reject_document

~~~text
Some("grapheme limit")
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
~~~

### header_link_uses_header_rels

~~~text
header link targets: ["https://attacker.example/"]
assertion `left == right` failed
  left: ["https://attacker.example/"]
 right: ["https://bank.example/"]
~~~

### header_types_not_merged

~~~text
page 1 text: "DEFAULT-HEADER\nFIRST-HEADER\nORPHAN-HEADER\nbody\n"
assertion failed: !(p[0].text.contains("DEFAULT-HEADER") && p[0].text.contains("FIRST-HEADER"))
~~~

### justified_line_is_flush

~~~text
"The quick brown fox jumps ": ink right edge 143.98 of 150
justified line ends at 143.97539
~~~

### bidi_jc_left_is_logical_start

~~~text
line x=72 w=24.492 (text area 72..540)
bidi paragraph with jc=left rendered at the left edge
~~~

### bidi_visual_table_is_mirrored

~~~text
first cell x=279.172 second cell x=510.7
first column of an RTL table is on the left
~~~

### corrupt_image_and_text

~~~text
called `Result::unwrap()` on an `Err` value: "invalid or oversized image"
~~~

### compact_selection

~~~text
assertion `left == right` failed
  left: 6
 right: 1
~~~

### alternate_content_image_drawn_once

~~~text
assertion `left == right` failed: AlternateContent Choice and Fallback both rendered
  left: 2
 right: 1
~~~

### docx_rtl_run_price

~~~text
visual LTR glyph order: "لايير 14.3 رعسلا"
price displays as "لايير 14.3 رعسلا"
~~~

### indentation_applied

~~~text
w:ind left=1in ignored, x=72
~~~

### block_revision

~~~text
assertion `left == right` failed
  left: None
 right: Some(Deletion)
~~~

### endnotes

~~~text
assertion failed: p[0].text.contains("endtext")
~~~

### kashida_never_inside_allah

~~~text
width 120: report ["[5 kashida] قـال الـلـه تـعـالى في", "[1 kashida] كـتابه الكريم والحمد", "[0 kashida] لله رب العالمين"]
kashida inserted inside الله at byte 11
~~~

### negative_top_margin_is_valid

~~~text
Some("invalid page geometry")
~~~

### nested_table_content_kept

~~~text
nested table text lost: "outer\n\n"
~~~

### list_levels_numbered_independently

~~~text
"1.  one\n2.  sub\n3.  two\n"
second top-level item misnumbered: "1.  one\n2.  sub\n3.  two\n"
~~~

### move_from_is_marked

~~~text
[("moved ", None), ("x ", None), ("moved", None)]
moved text duplicated with no revision marks
~~~

### paragraph_mark_rpr_does_not_format_runs

~~~text
pPr/rPr leaked into run: bold=true size=Some(36.0)
~~~

### odf_page_writing_mode_rtl

~~~text
section.rtl=None para bidi=Some(false) line.rtl=false
LibreOffice RTL page renders LTR
~~~

### odf_row_span_keeps_columns

~~~text
B=227 E=59
row 2 cells shifted into the spanned column
~~~

### long_hyperlink_target_opens

~~~text
Some("XML limit")
~~~

### long_paragraph_does_not_reject_document

~~~text
Some("paragraph limit")
~~~

### sections

~~~text
assertion `left == right` failed
  left: 1
 right: 2
~~~

### split_style_joining

~~~text
assertion `left == right` failed
  left: [72, 11, 69, 35]
 right: [72, 10, 71, 32]
~~~

### many_runs_do_not_reject_document

~~~text
Some("paragraph limit")
~~~

### overflow_notice

~~~text
called `Result::unwrap()` on an `Err` value: "page limit"
~~~

### bad_image_does_not_blank_page

~~~text
page with a GIF fails to render: Some("invalid or oversized image")
~~~

### golden_tolerance_misses_kashida_regression

~~~text
word swapped: 9506 changed channels, budget 3225
final period dropped: 48 changed channels, budget 3225
justification/kashida off: 73170 changed channels, budget 3225
Arabic comma -> Latin comma: 7686 changed channels, budget 3225
regressions that pass the golden tolerance: ["final period dropped"]
~~~

### external_inventory

~~~text
assertion `left == right` failed
  left: 0
 right: 3
~~~

### fallback_clusters

~~~text
assertion failed: pages[0].lines[0].line.glyphs.iter().all(|g| g.id != 0)
~~~

### line_break_draws_no_notdef

~~~text
assertion `left == right` failed: 1 .notdef glyphs drawn
  left: 1
 right: 0
~~~

### no_orphan_headers

~~~text
assertion failed: !p[0].text.contains("orphan")
~~~

### odf_external

~~~text
assertion `left == right` failed
  left: 0
 right: 2
~~~

### rtl_latin

~~~text
assertion `left == right` failed
  left: "York New"
 right: "New York"
~~~

### rtl_run_keeps_numbers_intact

~~~text
        3.14: rtl-run visual="14.3" plain visual="3.14"
assertion `left == right` failed: number reordered inside a w:rtl run
  left: "14.3"
 right: "3.14"
~~~

### text_box_content_kept

~~~text
text box content lost: "\n"
~~~

### table_break

~~~text
assertion `left == right` failed
  left: 1
 right: 2
~~~

### table_without_borders_has_no_lines

~~~text
assertion `left == right` failed: 8 border lines drawn for a borderless table
  left: 8
 right: 0
~~~

### style_cycle

~~~text
called `Result::unwrap()` on an `Err` value: "invalid style chain"
~~~

### sz_cs_does_not_override_latin_size

~~~text
assertion `left == right` failed
  left: Some(20.0)
 right: Some(10.0)
~~~

### bcs_off_does_not_unbold_latin

~~~text
assertion failed: first_para(&d).runs[0].format.bold
~~~

### wide_image_keeps_aspect_ratio

~~~text
image drawn 468x400 (source 2:1)
aspect ratio distorted: 468x400
~~~

### word_shape_with_gfxdata_opens

~~~text
Some("XML limit")
~~~

### vanish_text_is_hidden

~~~text
hidden text displayed: "SECRETshown\n"
~~~

### long_document_is_viewable

~~~text
error: layout limit
assertion failed: r.is_ok()
~~~

## Additional checks

The original Arabic search returned None for a normalized match expected on page zero. With contextual digits enabled the original Room 10:30 run used glyphs 125 and 124 instead of 400 and 399. The original Arabic stretching failed the one-per-word invariant.

### merged_bottom_border

~~~text
merged bottom border lost
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace
~~~

### endnote_reference_page

~~~text
note moved to the last page
~~~

### table_notes_on_reference_page

~~~text
table note lost its reference page
~~~

### style_parts_are_bounded

~~~text
called `Result::unwrap()` on an `Err` value: "invalid XML"
~~~
