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
