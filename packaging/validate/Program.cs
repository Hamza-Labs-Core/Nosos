// SPDX-License-Identifier: MPL-2.0
// Checks every .docx in a folder against the Office schemas and the rules
// between its parts. Any error fails the run.
using DocumentFormat.OpenXml;
using DocumentFormat.OpenXml.Packaging;
using DocumentFormat.OpenXml.Validation;

var files = Directory.GetFiles(args[0], "*.docx").Order().ToArray();
if (files.Length == 0)
{
    Console.Error.WriteLine("no files to check");
    return 1;
}
var failed = 0;
var validator = new OpenXmlValidator(FileFormatVersions.Microsoft365);
foreach (var file in files)
{
    try
    {
        using var doc = WordprocessingDocument.Open(file, false);
        var errors = validator.Validate(doc).ToArray();
        Console.WriteLine($"{Path.GetFileName(file)}: {errors.Length} errors");
        foreach (var error in errors)
        {
            Console.WriteLine($"  {error.Part?.Uri} {error.Path?.XPath}\n    {error.Description}");
        }
        failed += errors.Length == 0 ? 0 : 1;
    }
    catch (Exception error)
    {
        Console.WriteLine($"{Path.GetFileName(file)}: cannot be opened: {error.Message}");
        failed++;
    }
}
return failed == 0 ? 0 : 1;
