// SPDX-License-Identifier: MPL-2.0
use super::*;
use crate::{
    edit::{DocPos, EditSession},
    package::unpack,
    write::{write_docx, write_odt},
};

fn with(pic: Picture) -> EditSession {
    let mut doc = EditSession::new_blank(true);
    doc.insert_picture(DocPos::new(0, 0), pic).unwrap();
    assert!(doc.undo() && doc.redo());
    doc
}
fn first(s: &EditSession) -> &Picture {
    s.picture_at((0, None), 0).unwrap()
}
fn save(s: &EditSession) -> Vec<u8> {
    write_docx(s.document()).unwrap()
}
fn round(s: &EditSession) -> EditSession {
    EditSession::open(&save(s)).unwrap()
}

#[test]
fn chart_data_and_direction_survive_insert_edit_and_unrelated_save() {
    for kind in ["bar", "column", "line", "pie", "area"] {
        let chart = Chart::read(kind, "يناير;فبراير\nشرق;2;8\nغرب;4;6", true).unwrap();
        let doc = with(Artwork::Chart(chart).picture(300., 180.));
        let mut next = round(&doc);
        assert_eq!(first(&next).art, first(&doc).art);
        let parts = unpack(&save(&next)).unwrap();
        assert!(parts.keys().any(|k| k.starts_with("word/charts/")));
        next.insert_text(DocPos::new(0, 3), "بعد", None, false)
            .unwrap();
        let changed = unpack(&save(&next)).unwrap();
        for (k, v) in parts.iter().filter(|(k, _)| k.starts_with("word/charts/")) {
            assert_eq!(changed.get(k), Some(v))
        }
        let mut pic = first(&next).clone();
        pic.art = Some(Artwork::Chart(Chart::read(kind, "أ;ب\nقيم;-2;5", true).unwrap()).into());
        next.change_picture((0, None), 0, pic).unwrap();
        assert_eq!(first(&round(&next)).art, first(&next).art);
        #[cfg(feature = "bundled-fonts")]
        assert!(crate::layout(next.document()).unwrap()[0]
            .items
            .iter()
            .any(|i| matches!(i, Item::Path { .. })));
    }
    assert!(Chart::read("bar", "a;b\nset;NaN;1", false).is_none());
    assert!(Chart::read("bar", "a;b\nset;1", false).is_none());
}

#[test]
fn shapes_and_text_box_round_trip() {
    for geometry in [
        "textBox",
        "roundRect",
        "ellipse",
        "rightArrow",
        "wedgeRectCallout",
        "line",
        "star5",
        "ribbon",
        "rect",
    ] {
        let art = Artwork::Shape(Shape::new(geometry, "عنوان  & <text>\nمرحبا", true));
        let s = with(art.picture(155., 90.));
        let mut next = round(&s);
        assert_eq!(first(&next).art, first(&s).art);
        let mut pic = first(&next).clone();
        pic.art = Some(Artwork::Shape(Shape::new(geometry, "Edited", false)).into());
        next.change_picture((0, None), 0, pic).unwrap();
        assert_eq!(first(&round(&next)).art, first(&next).art);
        if geometry == "textBox" {
            let odt = write_odt(s.document()).unwrap();
            let reopened = EditSession::open(&odt).unwrap();
            assert_eq!(first(&reopened).art, first(&s).art);
        }
    }
}

#[test]
fn reset_preserves_media_and_removes_effects() {
    let data: Arc<[u8]> = b"\x89PNG\r\n\x1a\noriginal".as_slice().into();
    let fx = Effects {
        crop: [10000, 2000, 3000, 4000],
        rotation: 900000,
        brightness: 12000,
        contrast: -9000,
        recolor: Recolor::Sepia,
        border: Some(([1, 2, 3], 2.)),
        rounded: true,
    };
    let s = with(Picture {
        data: Some(data.clone()),
        effects: fx.clone(),
        width: 70.,
        height: 50.,
        ..Default::default()
    });
    let mut s = round(&s);
    assert_eq!(first(&s).effects, fx);
    let mut p = first(&s).clone();
    p.effects = Effects::default();
    s.change_picture((0, None), 0, p).unwrap();
    let reset = round(&s);
    assert_eq!(first(&reset).data.as_ref(), Some(&data));
    assert_eq!(first(&reset).effects, Effects::default());
    assert!(!first(&reset).cropped);
}

#[test]
fn ink_has_alternate_picture_and_paragraph_anchor() {
    for highlighter in [true, false] {
        let stroke = Ink {
            points: vec![[2., 2.], [20., 14.], [61., 4.]],
            color: [40, 80, 170],
            width: 4.,
            highlighter,
        };
        let mut p = Artwork::Ink(vec![stroke]).picture(64., 16.);
        p.anchor = Some([11., 3.]);
        p.floating = Some(
            Float {
                behind: highlighter,
                ..Default::default()
            }
            .into(),
        );
        let s = with(p);
        let parts = unpack(&save(&s)).unwrap();
        assert!(parts.keys().any(|k| k.ends_with(".svg")));
        let main = std::str::from_utf8(&parts["word/document.xml"]).unwrap();
        assert!(main.contains("wordprocessingInk") && main.contains("w14:contentPart"));
        assert_eq!(main.matches("<wp:anchor ").count(), 2);
        assert!(std::str::from_utf8(&parts["word/_rels/document.xml.rels"])
            .unwrap()
            .contains("relationships/customXml"));
        assert!(parts.iter().any(|(k, v)| k.starts_with("word/ink/")
            && std::str::from_utf8(v).unwrap().contains("contextRef")));
        assert!(parts.keys().any(|k| k.starts_with("word/ink/")));
        let mut s2 = round(&s);
        assert_eq!(first(&s2).art, first(&s).art);
        assert_eq!(first(&s2).anchor, Some([11., 3.]));
        s2.remove_picture((0, None), 0).unwrap();
        assert!(round(&s2).picture_at((0, None), 0).is_none());
    }
}

#[test]
fn smartart_uses_cache_or_rtl_layout_and_edits_only_the_node_text() {
    for cached in [true, false] {
        let base = save(&EditSession::new_blank(true));
        let parts = unpack(&base).unwrap();
        let main=std::str::from_utf8(&parts["word/document.xml"]).unwrap().replace("<w:body>",r#"<w:body><w:p><w:r><w:drawing xmlns:wp="wp" xmlns:dgm="diag" xmlns:a="a"><wp:inline><wp:extent cx="3810000" cy="1270000"/><wp:docPr id="7" name="Team"/><a:graphic><a:graphicData><dgm:relIds r:dm="diagram"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#);
        let rels=std::str::from_utf8(&parts["word/_rels/document.xml.rels"]).unwrap().replace("</Relationships>",r#"<Relationship Id="diagram" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/diagramData" Target="diagrams/data1.xml"/></Relationships>"#);
        let data = r#"<dgm:dataModel xmlns:dgm="diag" xmlns:a="a" dir="rtl"><dgm:ptLst><dgm:pt modelId="1"><dgm:t>  <a:p><a:r><a:t>فريق</a:t></a:r></a:p></dgm:t></dgm:pt><dgm:pt modelId="2"><dgm:t><a:p><a:r><a:t>Sales</a:t></a:r></a:p></dgm:t></dgm:pt></dgm:ptLst></dgm:dataModel>"#;
        let drawing = r#"<dsp:drawing xmlns:dsp="draw" xmlns:a="a"><dsp:sp><dsp:spPr><a:xfrm><a:off x="100" y="20"/><a:ext cx="100" cy="50"/></a:xfrm><a:prstGeom prst="ellipse"/></dsp:spPr><dsp:txBody><a:p><a:r><a:t>فريق</a:t></a:r></a:p></dsp:txBody></dsp:sp></dsp:drawing>"#;
        let mut files = std::collections::BTreeMap::from([
            ("word/document.xml".into(), main.into_bytes()),
            ("word/_rels/document.xml.rels".into(), rels.into_bytes()),
            ("word/diagrams/data1.xml".into(), data.as_bytes().to_vec()),
        ]);
        if cached {
            files.insert(
                "word/diagrams/drawing1.xml".into(),
                drawing.as_bytes().to_vec(),
            );
        }
        let bytes = crate::patch::repack(&base, files, false).unwrap();
        let mut doc = EditSession::open(&bytes).unwrap();
        doc.insert_text(DocPos::new(0, 3), "!", None, false)
            .unwrap();
        let unchanged = unpack(&save(&doc)).unwrap();
        assert_eq!(
            unchanged["word/diagrams/data1.xml"].as_ref(),
            data.as_bytes()
        );
        if cached {
            assert_eq!(
                unchanged["word/diagrams/drawing1.xml"].as_ref(),
                drawing.as_bytes()
            )
        }
        let mut pic = first(&doc).clone();
        let Artwork::Diagram(diagram) = Arc::make_mut(pic.art.as_mut().unwrap()) else {
            panic!("missing SmartArt")
        };
        if cached {
            assert_eq!(&*diagram.nodes[0].1.style.geometry, "ellipse")
        } else {
            assert!(diagram.nodes[0].0.x > diagram.nodes[1].0.x)
        }
        assert!(diagram.set_text(0, "إدارة & HR".into()));
        doc.change_picture((0, None), 0, pic).unwrap();
        let saved = unpack(&save(&doc)).unwrap();
        assert_eq!(
            saved["word/diagrams/data1.xml"].as_ref(),
            data.replace("فريق", "إدارة &amp; HR").as_bytes()
        );
        if cached {
            assert_eq!(
                saved["word/diagrams/drawing1.xml"].as_ref(),
                drawing.replace("فريق", "إدارة &amp; HR").as_bytes()
            )
        }
    }
}

#[test]
fn linked_chart_keeps_custom_content_on_adjacent_edits() {
    let chart = Chart::read("line", "A;B\nData;2;8", false).unwrap();
    let bytes = save(&with(Artwork::Chart(chart).picture(220., 135.)));
    let parts = unpack(&bytes).unwrap();
    let (path, chart) = parts
        .iter()
        .find(|(key, _)| key.starts_with("word/charts/"))
        .unwrap();
    let complex = std::str::from_utf8(chart)
        .unwrap()
        .replace(
            "</c:chartSpace>",
            r#"<c:externalData xmlns:r="r" r:id="workbook"/><c:extLst/></c:chartSpace>"#,
        )
        .into_bytes();
    let data =
        crate::patch::repack(&bytes, [(path.clone(), complex.clone())].into(), false).unwrap();
    let mut doc = EditSession::open(&data).unwrap();
    assert!(first(&doc).locked);
    doc.insert_text(DocPos::new(0, 3), "after", None, false)
        .unwrap();
    assert_eq!(
        unpack(&save(&doc)).unwrap()[path].as_ref(),
        complex.as_slice()
    );
}

#[test]
fn drawingml_ink_fallback_uses_path_coordinates_and_pen_color() {
    let xml = r#"<drawing><extent cx="1270000" cy="635000"/><wsp><spPr>
        <custGeom><pathLst><path w="1000" h="500" fill="none">
        <moveTo><pt x="10" y="20"/></moveTo><lnTo><pt x="500" y="450"/></lnTo>
        <cubicBezTo><pt x="600" y="350"/><pt x="700" y="80"/><pt x="900" y="100"/></cubicBezTo>
        </path></pathLst></custGeom><noFill/><ln w="25400"><solidFill><srgbClr val="FA8120"/></solidFill></ln>
        </spPr></wsp></drawing>"#;
    let tree = roxmltree::Document::parse(xml).unwrap();
    let (Artwork::Ink(strokes), true) = read_art(
        tree.root_element(),
        &Default::default(),
        &Default::default(),
        "",
        false,
    )
    .unwrap() else {
        panic!("expected a preserved ink fallback")
    };
    assert_eq!(strokes[0].width, 2.);
    assert_eq!(strokes[0].color, [250, 129, 32]);
    assert_eq!(strokes[0].points.first(), Some(&[1., 2.]));
    assert_eq!(strokes[0].points.last(), Some(&[90., 10.]));
}

#[test]
fn uncached_smartart_follows_parent_connections_and_mirrors_siblings() {
    let drawing = r#"<drawing><relIds dm="D"/></drawing>"#;
    let xml = br#"<dataModel dir="rtl"><ptLst>
        <pt modelId="a"><t>Chief</t></pt><pt modelId="b"><t>East</t></pt><pt modelId="c"><t>West</t></pt>
        </ptLst><cxnLst><cxn srcId="a" destId="b"/><cxn type="parOf" srcId="a" destId="c"/></cxnLst></dataModel>"#;
    let parts = [("diagrams/data1.xml".into(), xml.as_slice().into())].into();
    let rels = [("D".into(), ("diagrams/data1.xml".into(), false))].into();
    let tree = roxmltree::Document::parse(drawing).unwrap();
    let (Artwork::Diagram(d), false) =
        read_art(tree.root_element(), &rels, &parts, "", false).unwrap()
    else {
        panic!("expected an editable hierarchy")
    };
    assert_eq!(d.connectors, [(0, 1), (0, 2)]);
    assert!(d.nodes[0].0.y < d.nodes[1].0.y);
    assert!(d.nodes[1].0.x > d.nodes[2].0.x);
    assert!(d.nodes.iter().all(|(_, s)| s.rtl));
    assert!(d.with_labels("Chief\nEast").is_none());
    assert!(d.with_labels("Chief\nEast\nWest\nExtra").is_none());
    let edited = d.with_labels("مدير\nالشرق\nالغرب").unwrap();
    assert_eq!(edited.nodes[1].1.text, "الشرق");
    assert_eq!(d.nodes[1].1.text, "East");
}

#[test]
fn drawing_relationships_resolve_to_the_same_package_part() {
    use crate::package::part_path;
    let part = "word/diagrams/drawing7.xml";
    assert_eq!(part_path("word/", "diagrams/drawing7.xml"), part);
    assert_eq!(part_path("word/diagrams", "drawing7.xml"), part);
    assert_eq!(
        part_path("word/diagrams", "/word/diagrams/drawing7.xml"),
        part
    );
    assert_eq!(part_path("", part), part);
}
