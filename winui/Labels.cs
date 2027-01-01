using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly ComboBox labelMode = Choice("Source", "Manual", "Merge CSV");
    private readonly TextBox manual = new()
    {
        Header = "Label text", PlaceholderText = "Separate labels with a blank line.", AcceptsReturn = true, MaxLength = 32768,
        TextWrapping = TextWrapping.Wrap, MinHeight = 136, MaxHeight = 260
    };
    private readonly TextBox template = new()
    {
        Header = "Merge template", AcceptsReturn = true, MaxLength = 4096,
        TextWrapping = TextWrapping.Wrap, MinHeight = 112, MaxHeight = 260
    };
    private readonly ComboBox header = new() { Header = "Column", PlaceholderText = "Choose a field", HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly TextBlock csvSummary = Note("Choose a UTF-8 CSV with unique column names.");
    private readonly ComboBox stock = new() { Header = "Sheet preset", HorizontalAlignment = HorizontalAlignment.Stretch };
    private readonly TextBlock measurements = Note("");
    private readonly TextBox presetName = new() { Header = "Name for a new preset", MaxLength = 60 };
    private readonly ComboBox labelPaper = Choice("Sheet size", "A4", "US Letter");
    private readonly NumberBox columns = Number("Columns", 1, 12, 3);
    private readonly NumberBox rows = Number("Rows", 1, 30, 7);
    private readonly NumberBox across = Number("Width", 10, 216, 63.5);
    private readonly NumberBox down = Number("Height", 8, 297, 38.1);
    private readonly NumberBox left = Number("Left", 0, 216, 7.25);
    private readonly NumberBox top = Number("Top", 0, 297, 15.15);
    private readonly NumberBox pitchX = Number("Pitch X", 10, 216, 66);
    private readonly NumberBox pitchY = Number("Pitch Y", 8, 297, 38.1);
    private readonly NumberBox first = Number("First position", 1, 360, 1);
    private readonly NumberBox copies = Number("Copies each", 1, 2000, 1);
    private readonly NumberBox pointSize = Number("Type size (pt)", 6, 48, 12);
    private readonly CheckBox centered = new() { Content = "Center text", VerticalAlignment = VerticalAlignment.Bottom };
    private readonly CheckBox borders = new() { Content = "Print label borders" };
    private readonly CheckBox showGuides = new() { Content = "Preview guides", IsChecked = true };
    private JsonElement stocks;
    private string originalTemplate = "";
    private bool TemplateChanged => template.Text.ReplaceLineEndings("\n") != originalTemplate;
    private bool LabelsChanged => manual.Text.Length != 0 || TemplateChanged || !string.IsNullOrWhiteSpace(presetName.Text);

    private void BuildLabelControls()
    {
        var unload = ActionButton("Unload CSV", RemoveCsvAsync);
        var insert = ActionButton("Insert column", InsertColumnAsync);
        var merge = Column(csvSummary, FieldAction(header, insert), template, unload,
            Note("Use {Column} for a field. Double braces print as literal braces."));
        void Switch()
        {
            merge.Visibility = ShowIf(labelMode.SelectedIndex == 1);
            manual.Visibility = ShowIf(labelMode.SelectedIndex == 0);
            unload.Visibility = ShowIf(header.Items.Count > 0);
            insert.IsEnabled = header.SelectedIndex >= 0;
        }
        header.SelectionChanged += (_, _) => Switch();
        labelMode.SelectionChanged += (_, _) => Switch();
        Switch();
        var removePreset = ActionButton("Delete preset…", RemoveStockAsync);
        removePreset.Visibility = Visibility.Collapsed;
        var dimensions = new Expander
        {
            Header = "Customize sheet",
            Content = Column(labelPaper, Note("Dimensions are in mm. Pitch is the distance between label origins including any gap."),
                RustyUi.Tiles(new[] { columns, rows, across, down, left, top, pitchX, pitchY }, 112, 2),
                presetName, RustyUi.Toolbar(ActionButton("Save new preset", SaveStockAsync), removePreset)),
            HorizontalAlignment = HorizontalAlignment.Stretch, HorizontalContentAlignment = HorizontalAlignment.Stretch
        };
        void Measure()
        {
            double count = columns.Value * rows.Value;
            if (double.IsFinite(count) && count == Math.Truncate(count) && count > 0)
            {
                first.Maximum = count;
                if (first.Value > count) first.Value = count;
                first.Header = $"First cell (1–{count})";
            }
            measurements.Text = double.IsFinite(count) && double.IsFinite(across.Value) && double.IsFinite(down.Value)
                ? $"{labelPaper.SelectedItem} · {columns.Value} × {rows.Value} cells · {across.Value:g5} × {down.Value:g5} mm"
                : "Fill in the sheet dimensions to preview the labels.";
        }
        foreach (var box in new[] { columns, rows, across, down }) box.ValueChanged += (_, _) => Measure();
        labelPaper.SelectionChanged += (_, _) => Measure();
        Measure();
        stock.SelectionChanged += (_, _) =>
        {
            if (stock.SelectedIndex >= 0 && stocks.ValueKind == JsonValueKind.Array)
            {
                var selected = stocks[stock.SelectedIndex];
                removePreset.Visibility = ShowIf(selected.TryGetProperty("custom", out _));
                ApplyStock(selected.GetProperty("sheet"));
            }
        };
        showGuides.Click += async (_, _) =>
        {
            if (reviewedSettings == null) InvalidateProof();
            else await GuardAsync(() => SideAsync(side));
        };
        labelControls.Children.Add(FieldAction(labelMode, ActionButton("Open CSV…", OpenCsvAsync)));
        labelControls.Children.Add(manual);
        labelControls.Children.Add(merge);
        labelControls.Children.Add(Heading("Sheet and placement"));
        labelControls.Children.Add(stock);
        labelControls.Children.Add(measurements);
        labelControls.Children.Add(dimensions);
        labelControls.Children.Add(RustyUi.Cells((first, 1), (copies, 1)));
        labelControls.Children.Add(RustyUi.Cells((pointSize, 1), (centered, 1)));
        labelControls.Children.Add(RustyUi.Toolbar(borders, showGuides));
        labelControls.Children.Add(Note("Blue guides are preview-only. Check alignment on plain paper before printing on stock."));
        Watch(labelMode, manual, template, labelPaper, columns, rows, across, down, left, top, pitchX, pitchY,
            first, copies, pointSize, centered, borders);
    }

    private void ApplyStock(JsonElement sheet)
    {
        labelPaper.SelectedIndex = sheet.GetProperty("paper").GetString() == "A4" ? 0 : 1;
        columns.Value = sheet.GetProperty("columns").GetInt32();
        rows.Value = sheet.GetProperty("rows").GetInt32();
        left.Value = sheet.GetProperty("left").GetDouble();
        top.Value = sheet.GetProperty("top").GetDouble();
        across.Value = sheet.GetProperty("width").GetDouble();
        down.Value = sheet.GetProperty("height").GetDouble();
        pitchX.Value = sheet.GetProperty("pitch_x").GetDouble();
        pitchY.Value = sheet.GetProperty("pitch_y").GetDouble();
        first.Value = 1;
    }

    private object Geometry() => new
    {
        paper = labelPaper.SelectedIndex == 0 ? "A4" : "Letter",
        columns = Whole(columns), rows = Whole(rows), left = Amount(left), top = Amount(top),
        width = Amount(across), height = Amount(down), pitch_x = Amount(pitchX), pitch_y = Amount(pitchY)
    };

    private object LabelSettings()
    {
        bool csv = labelMode.SelectedIndex == 1;
        return new
        {
            kind = "labels", sheet = Geometry(), csv,
            text = (csv ? template.Text : manual.Text).ReplaceLineEndings("\n"),
            first = Whole(first), copies = Whole(copies), size = Amount(pointSize),
            center = centered.IsChecked == true, borders = borders.IsChecked == true
        };
    }

    private void SetStocks(JsonElement result, int selected = 0)
    {
        stock.SelectedIndex = -1;
        stocks = result;
        stock.ItemsSource = result.EnumerateArray().Select(s => s.GetProperty("name").GetString()).ToArray();
        stock.SelectedIndex = selected;
    }

    private async Task LoadStocksAsync() => SetStocks(await CallAsync(new { op = "stocks" }));

    private Task SaveStockAsync() => RunAsync("Saving sheet geometry…", async () =>
    {
        var result = await CallAsync(new { op = "new_stock", name = presetName.Text, sheet = Geometry() });
        SetStocks(result, result.GetArrayLength() - 1);
        presetName.Text = "";
        Notify("Saved paper and geometry only. Your label content stays in memory.", InfoBarSeverity.Success);
    });

    private Task RemoveStockAsync() => RunAsync("Removing preset…", async () =>
    {
        if (stock.SelectedIndex < 0 || !stocks[stock.SelectedIndex].TryGetProperty("custom", out var custom))
            throw new InvalidOperationException("Choose a saved preset. Built-in sheets cannot be deleted.");
        if (!await ConfirmAsync("Delete sheet preset?", $"Remove “{stock.SelectedItem}” from your saved sheets?", "Delete")) return;
        SetStocks(await CallAsync(new { op = "remove_stock", index = custom.GetInt32() }));
    });

    private async Task<bool> ReplaceTemplateAsync() => !TemplateChanged ||
        await ConfirmAsync("Discard this merge template?", "Edited fields and custom text will be lost. Your original CSV will not change.", "Discard");

    private Task OpenCsvAsync() => RunAsync("Reading CSV…", async () =>
    {
        if (await OpenFileAsync(".csv") is string path) await ImportAsync([path], false);
    });

    private void ApplyCsv(JsonElement result)
    {
        string[] headers = result.GetProperty("headers").EnumerateArray().Select(field => field.GetString() ?? "").ToArray();
        header.ItemsSource = headers;
        header.SelectedIndex = 0;
        csvSummary.Text = $"{result.GetProperty("name")} · {result.GetProperty("count")} rows";
        originalTemplate = string.Join("\n", headers.Take(3).Select(column => $"{{{column}}}"));
        template.Text = originalTemplate;
        labelMode.SelectedIndex = 1;
        InvalidateProof();
    }

    private Task RemoveCsvAsync() => RunAsync("Unloading CSV…", async () =>
    {
        if (!await ReplaceTemplateAsync()) return;
        await CallAsync(new { op = "forget_csv" });
        InvalidateProof();
        header.ItemsSource = null;
        originalTemplate = template.Text = "";
        csvSummary.Text = "Choose a UTF-8 CSV with unique column names.";
        labelMode.SelectedIndex = 0;
    });

    private Task InsertColumnAsync()
    {
        if (header.SelectedItem is not string name) throw new InvalidOperationException("Choose a column from a CSV first.");
        string field = $"{{{name}}}";
        int start = template.SelectionStart;
        if (template.Text.Length - template.SelectionLength + field.Length > template.MaxLength)
            throw new InvalidOperationException("The merge template is too long.");
        template.SelectedText = field;
        template.Select(start + field.Length, 0);
        template.Focus(FocusState.Programmatic);
        return Task.CompletedTask;
    }
}
