# The Nosos editor and Word

What the desktop editor does today beside what people do in Word every day, and
the order in which to close the gaps. It describes `main` at version 0.1.6. The
aim is an editor that is better than Word for everyday work in Arabic and
English, not one with the same list of buttons.

**How each line was checked**

- **T**: a test in this repository does it and passes in the checks of `main`.
  The test is named where one covers the line.
- **R**: read in the code only. Nobody has run it for this document.

Word's side comes from common knowledge of the program. No line was checked
against a running copy of Word, and no saved file was opened in one.

**Weight**: *High* stops everyday work or can lose some of it. *Medium* slows
it down. *Low* is rarely missed.
**Size** (of the missing part): *S* is a day or less, *M* a few days, *L* a week
or more.

## Opening and starting

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Open a file to edit it | Every way of opening a file shows it in the editor | Nothing | High | S | T `every_start_opens_the_editor` |
| Open another file, or a new one, from the editor | New, with Ctrl+N, and Open, with Ctrl+O | Nothing | High | M | T `a_document_opens_in_an_untouched_window_and_beside_one_in_use` |
| Pick a file in the system's window | Open, Save as, Export and pictures have it on the three systems. The path is typed only on a Linux desktop without one | Nothing | High | M | T `a_document_is_saved_where_the_system_window_says`, `a_picture_is_chosen_in_the_system_window` |
| Recent files | The last 10 in the File menu and the command field, with pinning | The list of Windows on the taskbar button and of macOS in the Dock | Medium | S | T `recent_files_are_the_ones_opened_and_saved_in_any_window` |
| Open DOCX and ODT | Both, with limits on size that stop a hostile file | `.doc` and `.rtf` | Low | L | T `english`, `arabic`, `odf_list_table_image`, `zip_limits` |
| Open a file that holds charts or shapes | The editor shows the rest and says so | Drawing them | High | M | R |
| Open a file with a floating picture | Opened and drawn, with the text beside one at the left or right | Moving it, and the other ways to wrap | Medium | M | T `beside` tests |

## Saving

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Ctrl+S | Opens Save As every time | Saving over the open file | High | M | T `safe_save_and_export` |
| Save a file that has pictures, headers, footers, notes, comments or tracked changes | Refused, so that nothing is lost | Saving it with those parts kept | High | L | T `tracked_changes_even_without_text_cannot_be_flattened_on_save`; the other parts R |
| Keep the file's styles, theme, fonts and settings | Kept. Only the paragraphs that were edited are written, and theme fonts and colours stay named by the theme unless they were changed | Nothing | High | L | T `a_save_keeps_theme_names_unless_the_property_was_changed`, `text_joined_to_another_paragraph_keeps_its_theme_names` |
| Save As | The system's own window, which asks before a file is replaced | Nothing | High | M | T `safe_save_and_export`, `a_document_is_saved_where_the_system_window_says` |
| Get work back after a crash | Nothing | Recovery copies | High | M | R |
| Save when closing | The question offers Discard and Cancel only | Save as the first answer | High | S | R |
| Know that something else changed the file | Cannot arise, because the file is never saved over | A check at each save | High | S | R |
| Export | DOCX, Markdown, HTML and plain text | PDF (see Printing) | Medium | M | T `safe_save_and_export`, `cli_new_and_export_roundtrip` |

## Formatting text

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Bold, italic, underline, strikethrough | Buttons, with Ctrl+B, I and U | Other kinds of underline | Low | S | T `keyboard_and_shell` |
| Font | Every font of the computer, with a search, a preview and the last ones on top; for all text, or for the Latin or the Arabic part. A missing font is named, and the file keeps its name | Fonts embedded in the file | Low | M | T `fonts`, `text_is_drawn_in_the_fonts_of_the_computer` |
| Size | Any from 1 to 1638 pt, typed or from a list; larger and smaller by a point with the keyboard | Nothing | Medium | S | T `any_size_is_typed_and_the_keys_change_it_by_a_point` |
| Text colour | The colours of the document's theme with their lighter and darker ones, common and last ones, and any other, mixed or typed. A colour of the theme keeps its name in the file | Nothing | Medium | S | T `a_colour_of_the_theme_keeps_its_name_in_the_file`, `any_colour_is_typed_and_is_among_the_last_ones_after_that` |
| Highlight | Drawn, and kept by the engine | A button | Medium | S | R |
| Superscript and subscript | Nothing | Both, with their shortcuts | Medium | M | R |
| Clear formatting, copy formatting | Nothing | Both | Medium | S | R |
| Format text in a table cell | Nothing: a cell is plain text | Everything above | High | M | R |
| Paste with formatting | Plain text only | Formatted paste, with plain text one key away | High | M | R |

## Paragraphs and styles

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Align, justify | All four, following the direction of the paragraph. Arabic is justified by kashida | Shortcuts (Ctrl+L, E, R, J) | Medium | S | T `hit_test_format_and_navigate_across_pages_and_table_cells`, `justified_line_is_flush`, `kashida_report_golden_paragraph` |
| Line spacing | Six steps | Exact values, space before and after | Medium | S | R |
| Space between paragraphs | Drawn as in Word: the larger of the space after one and before the next, or both where the file asks for that, and none between paragraphs of one style that say so. In cells, headers and notes too | Changing it | Medium | S | T `paragraphs_stand_where_word_puts_them` (drawing); the rest R |
| Height of Arabic lines | As with the font the file names, also when its letters are drawn in the bundled one because the computer has no such font | Nothing | Medium | M | T `arabic_lines_are_as_high_as_in_word` |
| Indents | Start, end, first line and hanging, in the paragraph window | The ruler, buttons and shortcuts | Medium | S | T `a_paragraph_takes_its_indents_from_the_dialog`, `an_indent_that_was_not_touched_stays_as_the_file_has_it` |
| Headings | Levels 1 to 6. Enter after a heading starts body text | The text does not take the look of a heading until the file is opened again | High | M | T `heading_enter_resets_heading_and_table_and_page_break_work`; the look R |
| The file's own styles | Drawn | A list to pick from, changing a style, making one from the selection | High | L | T `inheritance_review_and_links` (drawing); the rest R |
| Shading of words | Drawn. A pattern is drawn as one even colour | Changing it | Medium | S | T `run_shading_is_drawn_under_the_text_and_highlight_goes_before_it` (drawing); the rest R |
| Borders and shading of a paragraph, tab stops | Drawn. Waves and art borders are drawn as plain lines | Changing them | Medium | M | T `paragraphs_with_the_same_borders_share_one_box`, `a_box_stays_open_where_the_page_ends` (drawing); the rest R |

## Lists

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Bullets and numbers | Both, numbered again after every edit. Enter starts the next item | Starting a list by typing `- ` or `1. ` | Medium | S | T `lists_built_by_hand_keep_their_own_numbering` |
| Levels | Drawn and kept | Tab and Shift+Tab to change the level | High | S | T `list_levels_numbered_independently` (drawing); the rest R |
| Number formats, restart, continue | Drawn and kept, with Arabic letters | Any way to change them | Medium | M | T `numbering_overrides` (drawing); the rest R |

## Tables

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Insert a table | Two rows by two columns | Picking a size | High | S | T `keyboard_and_shell` |
| Type in cells | One plain line in each; Tab goes to the next, in reading order also in Arabic | Paragraphs, lists and pictures in a cell; Tab at the end adding a row | High | L | T `tab_visits_wrapped_cells_in_logical_order_in_both_directions` |
| Add, delete and move rows and columns | Nothing | All of it | High | M | R |
| Merge and split cells | Drawn | Doing it | Medium | M | T `merged_paginated_table` (drawing); the rest R |
| Column widths, borders, shading | Drawn, with the header row and bands of the table's style, and lines of the file's width, double ones too | Changing them, with the mouse too | High | M | T `table_without_borders_has_no_lines`, `table_lines_have_the_width_and_kind_of_the_file`, `a_table_style_shades_its_header_and_bands` (drawing); the rest R |
| Right-to-left tables | Drawn mirrored | A button for the direction of the table | Medium | S | T `bidi_visual_table_is_mirrored` |

## Pictures and objects

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| See pictures | In the line and floating, for PNG, JPEG, GIF and BMP | EMF, WMF and SVG | Medium | L | T `inline_png`, `wide_image_keeps_aspect_ratio` |
| Insert, replace, delete a picture | From a file, by drop and by paste | Pictures in table cells | Medium | M | T `a_picture_is_put_in_changed_and_saved` |
| Resize, move, wrap text | Handles on the page and a width in centimeters; in the line, or left or right with text beside it; a description for screen readers | Moving by drag, cropping, other ways to wrap | Medium | M | T `a_picture_is_put_in_changed_and_saved` |
| Text boxes, shapes | The words in a text box are kept; the shape is not drawn | Drawing simple shapes | Medium | L | T `text_box_content_kept` |
| Charts, SmartArt, equations | An equation is shown as plain text, the others not at all | Drawing the picture the file holds of each | Medium | L | R |

## Headers, footers and notes

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| See headers and footers | Yes, with first, odd and even pages and one set for each section | None | Low | S | T `header_types_not_merged`, `header_space_even_and_footnote` |
| Edit them | In place, on the page, with page numbers in 123 or ١٢٣ digits, other ones for the first and even pages, and a set for each section | The date, pictures in them, page numbers in their tables | Medium | M | T `a_header_is_written_on_the_page_and_is_one_step`, `page_numbers_go_in_the_footer_in_the_digits_chosen`, `first_and_even_pages_have_their_own` |
| See footnotes and endnotes | At the foot of the page and at the end | None | Low | S | T `endnotes`, `table_notes_on_reference_page` |
| Add and edit notes | Nothing | Both | Medium | M | R |

## Page setup and sections

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Paper size, orientation, margins | Set for the document, a section or from a paragraph on. A new document is A4 | Gutter and mirrored margins | Low | S | T `sections`, `the_pages_are_set_up_in_a_dialog` |
| Page breaks | Ctrl+Enter, and a new section with other pages | Columns and other section breaks | Medium | M | T `keyboard_and_shell` |
| Columns | Laid out as one column | Drawing and setting them | Medium | L | R |
| See pages one after the other | One page at a time; scrolling stops at its edge | Continuous scrolling | High | L | R |

## Comments and tracked changes

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| See comments | Their text is shown with the document | Showing them beside the text they are about | Medium | M | R |
| Add, answer, resolve | Nothing | All three | High | L | R |
| See tracked changes | Inserted, deleted and moved text is marked | Who changed it and when | Medium | S | T `inheritance_review_and_links`, `move_from_is_marked` |
| Accept, reject, record | Nothing | All three | High | L | R |

## Find and replace

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Find | Ctrl+F, in the body, tables, headers, footers, footnotes, endnotes and comments. It ignores Arabic vowel marks and the forms of alef | Selecting a match in a header, footer, note or comment: it is only highlighted | Low | M | T `normalized_search`, `search_marks_headers_footers_notes_and_comments` |
| Replace | One match or all of them, as one step to undo, in the body, tables, headers and footers. The new text keeps the formatting | Notes and comments | Low | M | T `all_matches_are_one_step_and_the_notice_counts_them`, `replace_all_goes_over_the_headers_in_the_same_step` |
| Go to a page or a heading | The outline and the page thumbnails | A page number to type | Low | S | R |

## Links, contents and references

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Links | Added, changed and removed (Ctrl+K), to a web or mail address or to a heading or bookmark, and shown before they are followed | Screen tips, and links on pictures | Low | S | R |
| Table of contents | Shown as text. The outline pane goes to any heading | Inserting and updating one | High | M | R |
| Bookmarks, cross-references, captions | Their text is shown | Adding and updating them | Low | L | R |

## Spelling

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Spelling as you type | Arabic and English together in one document, offline, with suggestions, Ignore and a dictionary of one's own. Each text in the language the file gives it | Other languages, lines in headers that are not open, choosing the language of a text | Medium | M | T `each_text_is_checked_in_its_own_language`, `a_word_is_put_right_by_keyboard` |
| Automatic correction, word count | A word count in the status bar | The count of a selection; a short list of corrections | Medium | S | R |

## Printing and PDF

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Print | Nothing | The system's print window | High | L | R |
| Save as PDF | Nothing | PDF with real text, links and headings | High | L | R |

## Keyboard, mouse and menus

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Move and select with the keyboard | Arrows, Ctrl+arrows, Home, End, Page Up and Page Down, with Shift for some. Ctrl+Backspace and Ctrl+Delete delete a word | Home and End go to the ends of the paragraph, not of the line. Ctrl+Home, Ctrl+End | High | S | T `ltr_paragraph_with_wrapped_arabic_does_not_skip_lines_on_right` (arrows), `the_keys_delete_a_word_and_alone_a_letter`; the rest R |
| Select with the mouse | Drag | Double click for a word, three for a paragraph, Shift+click, scrolling while dragging | High | S | R |
| Menu on right click | Nothing | Cut, copy, paste, links, spelling, rows and columns, by what is under the pointer | High | M | R |
| Find any command by name | Alt+Q, in both languages | None | Low | S | T titlebar tests |
| Undo and redo | Both, with the selection restored | None | Low | S | T `coalesced_typing_preserves_checkpoint_selection_and_redo_caret` |
| Screen readers | The current paragraph can be read, selected and edited | The whole document | Medium | L | T `accessible_actions_edit_the_active_paragraph_and_follow_ui_language` |

## Arabic and right to left

| What people do | Works today | Missing | Weight | Size | Checked |
|---|---|---|---|---|---|
| Shape and order mixed text | Yes, with numbers and prices in reading order | None | Low | S | T `rtl_run_keeps_numbers_intact`, `b1_docx_price_clause_reads_from_the_right` |
| Justify by kashida | Yes, and never inside the name of God | Choosing how strong | Low | S | T `kashida_never_inside_allah`, `kashida_respects_zwnj` |
| Start typing Arabic in an English paragraph | The text is shaped. It is not marked as Arabic, so Word may use another font and size for it | Marking it, and turning an empty paragraph by the first letter typed | High | S | R |
| Set the direction | Two buttons for the paragraph | Shortcuts (Ctrl+left Shift, Ctrl+right Shift) | Medium | S | T `keyboard_and_shell` |
| Arabic digits, Hijri dates | Drawn as typed | A choice for each document; dates to insert | Medium | M | R |
| Arabic interface | All of it, mirrored | None | Low | S | T `editor_buttons_are_named_by_their_tooltips_in_both_languages` |

## Build batches, in order

Each is one pull request. The order puts losing work first, then what stops
everyday editing, then what people expect of a word processor.

1. **Saving with nothing lost.** Ctrl+S saves over the open file through a
   second file that takes its place. Parts the editor does not understand stay
   as they were, byte for byte, and only edited paragraphs are written. Copies
   of unsaved work for after a crash. *Better than Word:* Word writes the whole
   file again at each save, changing parts nobody touched, and keeps a recovery
   copy every ten minutes. Here one is kept seconds after a change.
2. **Starting and files.** New in the editor, the system's Open and Save windows
   on the three systems, recent files. *Choice:* one window for every document,
   ready to edit as soon as it opens, where Word has a separate reading view and
   a yellow bar.
3. **Moving, selecting and finding.** Home and End on the line, word and
   paragraph selection with the mouse, a menu on right click, find and replace
   in the editor. *Choice:* search ignores vowel marks and the forms of alef by
   default, with a switch for an exact match.
4. **Continuous pages.** Scrolling through the whole document, drawing only the
   pages in view. Later batches with handles on the page need it.
5. **Text and paragraph formatting.** Highlight, indents, spacing, list levels with Tab, clear and
   copy formatting, and typing that marks Arabic as Arabic. *Choice:* Tab at
   the start of a list item changes its level, and anywhere else it is a tab.
6. **Styles.** The file's own styles in a list that shows their look, applied
   with their look at once, and changed from the selection in one step.
   *Choice:* formatting a whole paragraph by hand offers to change its style,
   so that documents stay easy to restyle.
7. **Rich paste and links.** Formatted paste from web pages, Word and mail,
   cleaned to the styles of the document. Adding and changing links.
   *Choice:* paste takes the look of where it lands and keeps only meaning
   (bold, links, lists, tables), where Word brings foreign fonts with it.
8. **Tables, part one.** Cells as small documents with all formatting, a size
   to pick, rows and columns to add and delete.
9. **Tables, part two.** Widths by mouse, merging, borders, shading, header
   rows and the direction of the table.
10. **Pictures.** Insert, paste, drop, resize, describe, and three ways to wrap.
    *Choice:* a picture keeps its place beside its paragraph unless it is
    pinned, so that text typed above does not scatter the page.
11. **PDF and printing.** One path for both, from the pages the editor draws,
    so that paper is what the screen shows.
12. **Page setup, headers and footers.** Paper, margins, sections, page numbers,
    editing in place.
13. **Comments and tracked changes.** See who and when, answer, resolve, accept,
    reject, record.
14. **Contents and notes.** A table of contents that updates itself when saving
    or printing, footnotes and endnotes. *Choice:* no "update field" to
    remember.
15. **Spelling.** Arabic and English at once, on the device, with nothing sent
    anywhere.
16. **Drawing more objects.** Columns, simple shapes, charts from the picture
    the file holds, equations.
