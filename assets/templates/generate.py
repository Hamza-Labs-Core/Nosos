# SPDX-License-Identifier: MPL-2.0
"""Regenerate the twelve embedded DOCX documents with Python's standard library."""
from pathlib import Path
from xml.sax.saxutils import escape
from zipfile import ZipFile, ZipInfo, ZIP_DEFLATED

# title, masthead, opening, table, two sections, footer
documents = [
("Business Letter", "North Studio  /  Client Services", "12 May 2026   ·   Dear Ms Reed,",
"Reference|Subject;NS-042|Confirmation of delivery",
"Delivery arrangements", "Your order will arrive on 18 May between 9 and 11 am. Our team will install the display before the showroom opens.",
"Confirmation", "Please confirm access to the loading bay by 15 May.\nYours sincerely,\nMaya Ali  ·  Account Manager", "North Studio   /   Correspondence"),
("Report", "Operations  /  Quarter 2", "Service review   ·   Prepared by the operations team",
"Measure|Target|Actual;On-time orders|95%|97%;Returns|3%|2%",
"Executive summary", "Earlier dispatch cut late deliveries by half. Returns stayed below target for the third consecutive month.",
"Recommendations", "Extend the morning dispatch trial to the west depot. Review staffing costs and customer feedback at the end of June.", "Operations   /   Internal report"),
("Invoice", "North Studio  /  Accounts", "INV-1042   ·   Issued 12 May 2026   ·   Due 26 May 2026",
"Service|Hours|Rate|Amount;Design|8|75|600;Proofing|2|50|100;Total (USD)| | |700",
"Bill to", "Cedar Gallery   ·   14 Market Square   ·   Purchasing department",
"Payment terms", "Please pay within 14 days using the agreed bank details. Include INV-1042 as the payment reference.", "North Studio   /   Accounts receivable"),
("Meeting Minutes", "Product team  /  Weekly review", "12 May 2026   ·   10:00–10:45   ·   Chair: Dana Aziz",
"Action|Owner|Due;Test checkout|Noor|14 May;Publish guide|Sam|17 May",
"Decisions", "The team approved a limited launch for returning customers. Support will collect feedback during the first week.",
"Next meeting", "19 May at 10:00 in Room 3. Bring the launch metrics and a list of unresolved customer questions.", "Product team   /   Meeting record"),
("Résumé", "Lina Omar  /  Product designer", "Cairo   ·   lina@example.com   ·   Available for remote work",
"Skills|Tools;Research and prototyping|Figma, Penpot;Data analysis|SQL, spreadsheets",
"Experience", "Senior designer  ·  Cedar Studio  ·  2022–Present\nLed a bilingual checkout redesign that reduced abandoned orders by 18%. Mentored three junior designers.",
"Education", "BA in Visual Communication  ·  Class of 2020\nLanguages  ·  Arabic and English", "Lina Omar   /   Professional profile"),
("Project Proposal", "Community Library  /  Digital services", "A searchable catalogue for the local history collection",
"Milestone|Duration|Cost (USD);Inventory|2 weeks|800;Digitisation|4 weeks|2400;Release|1 week|400",
"Scope and outcome", "Publish 600 searchable records with bilingual descriptions. Train two volunteers to maintain the catalogue.",
"Approval requested", "Approve a budget of USD 3,600 and reserve the scanning room for July. The librarian will review a sample before publication.", "Community Library   /   Planning"),
("خطاب رسمي", "استوديو الشمال  /  خدمة العملاء", "١٢ مايو ٢٠٢٦   ·   السيدة مريم المحترمة،",
"المرجع|الموضوع;٤٢|تأكيد موعد التسليم",
"ترتيبات التسليم", "يسرنا إبلاغكم بأن طلبكم سيصل يوم ١٨ مايو بين التاسعة والحادية عشرة صباحًا. وسيتولى فريقنا تركيب منصة العرض قبل افتتاح المعرض.",
"تأكيد الموعد", "نرجو تأكيد إمكانية دخول فريقنا إلى منطقة التحميل بحلول ١٥ مايو.\nوتفضلوا بقبول فائق الاحترام،\nمايا علي  ·  مديرة الحسابات", "استوديو الشمال  /  المراسلات"),
("تقرير", "إدارة العمليات  /  الربع الثاني", "مراجعة جودة الخدمة  ·  إعداد فريق العمليات",
"المؤشر|المستهدف|الفعلي;التسليم في الموعد|٩٥٪|٩٧٪;المرتجعات|٣٪|٢٪",
"الملخص التنفيذي", "انخفض عدد الطلبات المتأخرة إلى النصف بعد تبكير موعد الشحن. وبقيت نسبة المرتجعات دون الحد المستهدف للشهر الثالث على التوالي.",
"التوصيات", "نوصي بتجربة الشحن الصباحي في المستودع الغربي ومراجعة تكاليف التشغيل وآراء العملاء في نهاية يونيو.", "إدارة العمليات  /  تقرير داخلي"),
("فاتورة", "استوديو الشمال  /  الحسابات", "فاتورة رقم ١٠٤٢  ·  الإصدار ١٢ مايو ٢٠٢٦  ·  الاستحقاق ٢٦ مايو ٢٠٢٦",
"الخدمة|الساعات|السعر|المبلغ;تصميم|٨|٧٥|٦٠٠;تدقيق|٢|٥٠|١٠٠;الإجمالي بالدولار| | |٧٠٠",
"العميل", "معرض الأرز  ·  ١٤ ميدان السوق  ·  قسم المشتريات",
"شروط السداد", "يرجى تحويل المبلغ خلال ١٤ يومًا إلى الحساب المتفق عليه وذكر رقم الفاتورة ١٠٤٢ في مرجع التحويل.", "استوديو الشمال  /  حسابات العملاء"),
("محضر اجتماع", "فريق المنتج  /  المراجعة الأسبوعية", "١٢ مايو ٢٠٢٦  ·  ١٠:٠٠–١٠:٤٥  ·  برئاسة دانا عزيز",
"المهمة|المسؤول|الموعد;اختبار الدفع|نور|١٤ مايو;نشر الدليل|سامي|١٧ مايو",
"القرارات", "وافق الفريق على إطلاق تجريبي للعملاء الحاليين. يجمع فريق الدعم ملاحظاتهم خلال الأسبوع الأول.",
"الاجتماع المقبل", "١٩ مايو الساعة العاشرة صباحًا في القاعة الثالثة. يرجى إحضار مؤشرات الإطلاق وأسئلة العملاء المعلّقة.", "فريق المنتج  /  سجل الاجتماعات"),
("السيرة الذاتية", "لينا عمر  /  مصممة منتجات", "القاهرة  ·  lina@example.com  ·  متاحة للعمل عن بُعد",
"المهارات|الأدوات;البحث والنمذجة|فيغما وبنبوت;تحليل البيانات|قواعد البيانات والجداول",
"الخبرة المهنية", "مصممة أولى  ·  استوديو الأرز  ·  ٢٠٢٢ حتى الآن\nقدت إعادة تصميم عملية الدفع بلغتين، فانخفضت الطلبات غير المكتملة بنسبة ١٨٪. وأشرفت على تدريب ثلاثة مصممين.",
"التعليم", "بكالوريوس الاتصال البصري  ·  دفعة ٢٠٢٠\nاللغات  ·  العربية والإنجليزية", "لينا عمر  /  الملف المهني"),
("مقترح مشروع", "مكتبة الحي  /  الخدمات الرقمية", "فهرس قابل للبحث لمجموعة التاريخ المحلي",
"المرحلة|المدة|التكلفة بالدولار;الجرد|أسبوعان|٨٠٠;الرقمنة|أربعة أسابيع|٢٤٠٠;النشر|أسبوع|٤٠٠",
"النطاق والنتائج", "نشر ٦٠٠ سجل مع وصف باللغتين العربية والإنجليزية وتدريب متطوعين اثنين على تحديث الفهرس.",
"الموافقة المطلوبة", "نطلب اعتماد ميزانية قدرها ٣٦٠٠ دولار وحجز غرفة المسح الضوئي لشهر يوليو. يراجع أمين المكتبة عينة من السجلات قبل النشر.", "مكتبة الحي  /  التخطيط"),
]

W = "http://schemas.openxmlformats.org/wordprocessingml/2006/main"
R = "http://schemas.openxmlformats.org/officeDocument/2006/relationships"
PKG = "http://schemas.openxmlformats.org/package/2006"


def relationships(parts):
    items = "".join(f'<Relationship Id="rId{i}" Type="{R}/{kind}" Target="{path}"/>'
                    for i, (kind, path) in enumerate(parts, 1))
    return f'<Relationships xmlns="{PKG}/relationships">{items}</Relationships>'


def generate(index, data):
    title, brand, lead, grid, first, detail, second, close, footer = data
    rtl = index >= 6
    direction = '<w:bidi/>' if rtl else '<w:bidi w:val="0"/>'
    accent = ("11675F", "284C83", "7A4223", "534286", "135C77", "35623F")[index % 6]
    styles = []
    for name, size, color, after in [
        ("Normal", 24, "233345", 140), ("Title", 48, accent, 220),
        ("Heading1", 30, accent, 90), ("Label", 21, accent, 100),
        ("Column", 22, "FFFFFF", 60), ("Cell", 22, "233345", 60),
    ]:
        bold = "" if name in ("Normal", "Cell") else "<w:b/><w:bCs/>"
        heading = '<w:outlineLvl w:val="0"/>' if name == "Heading1" else ""
        default = ' w:default="1"' if name == "Normal" else ""
        # No w:jc: text starts at the side its direction starts from. In a w:bidi
        # paragraph Word reads "right" as the far edge, which is on the left.
        styles.append(f'<w:style w:type="paragraph"{default} w:styleId="{name}"><w:name w:val="{name}"/>'
                      f'<w:pPr>{direction}<w:spacing w:before="80" w:after="{after}"/>'
                      f'{heading}</w:pPr><w:rPr>{bold}'
                      f'<w:color w:val="{color}"/><w:sz w:val="{size}"/><w:szCs w:val="{size}"/>'
                      '</w:rPr></w:style>')

    def para(value, style="Normal"):
        return "".join(f'<w:p><w:pPr><w:pStyle w:val="{style}"/>{direction}</w:pPr>'
                       f'<w:r><w:rPr><w:rtl w:val="{int(rtl)}"/></w:rPr>'
                       f'<w:t>{escape(line)}</w:t></w:r></w:p>' for line in value.splitlines())

    rows = [row.split("|") for row in grid.split(";")]
    width = 9000 // len(rows[0])
    columns = f'<w:gridCol w:w="{width}"/>' * len(rows[0])
    table = (f'<w:tbl><w:tblPr><w:bidiVisual w:val="{int(rtl)}"/>'
             f'<w:tblW w:w="9000" w:type="dxa"/></w:tblPr><w:tblGrid>{columns}</w:tblGrid>')
    for i, row in enumerate(rows):
        assert len(row) == len(rows[0])
        fill = accent if not i else ("EEF3F6" if i % 2 else "F7F9FB")
        table += "<w:tr>"
        for cell in row:
            table += (f'<w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/>'
                      f'<w:shd w:val="clear" w:fill="{fill}"/></w:tcPr>'
                      f'{para(cell, "Cell" if i else "Column")}</w:tc>')
        table += "</w:tr>"
    body = (para(title, "Title") + para(lead) + table + "</w:tbl>"
            + para(first, "Heading1") + para(detail) + para(second, "Heading1") + para(close))
    section = ('<w:sectPr><w:headerReference w:type="default" r:id="rId1"/>'
               '<w:footerReference w:type="default" r:id="rId2"/><w:pgSz w:w="11906" w:h="16838"/>'
               '<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" '
               f'w:header="720" w:footer="720" w:gutter="0"/>{direction}</w:sectPr>')
    types = {"document": "document.main", "styles": "styles", "header1": "header", "footer1": "footer"}
    overrides = "".join(f'<Override PartName="/word/{part}.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>' for part, kind in types.items())
    files = {
        "[Content_Types].xml": f'<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>{overrides}</Types>',
        "_rels/.rels": relationships([("officeDocument", "word/document.xml")]),
        "word/_rels/document.xml.rels": relationships([("header", "header1.xml"), ("footer", "footer1.xml"), ("styles", "styles.xml")]),
        "word/styles.xml": f'<w:styles xmlns:w="{W}">{"".join(styles)}</w:styles>',
        "word/header1.xml": f'<w:hdr xmlns:w="{W}">{para(brand, "Label")}</w:hdr>',
        "word/footer1.xml": f'<w:ftr xmlns:w="{W}">{para(footer, "Label")}</w:ftr>',
        "word/document.xml": f'<w:document xmlns:w="{W}" xmlns:r="{R}"><w:body>{body}{section}</w:body></w:document>',
    }
    name = ("ar" if rtl else "en") + str(index % 6) + ".docx"
    with ZipFile(Path(__file__).with_name(name), "w") as out:
        for path, xml in files.items():
            out.writestr(ZipInfo(path), xml.encode(), compress_type=ZIP_DEFLATED)


if __name__ == "__main__":
    for index, data in enumerate(documents):
        generate(index, data)
