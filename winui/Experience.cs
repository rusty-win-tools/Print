using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;
using Microsoft.UI.Xaml.Media;
using Microsoft.UI.Xaml.Media.Imaging;
using Windows.ApplicationModel.DataTransfer;
using Windows.Storage.Pickers;
using Windows.Storage.Streams;
using Windows.System;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private enum Desk { Pages, Booklet, Labels, Printers }
    private readonly Grid station = new();
    private readonly ContentControl body = new()
    {
        HorizontalContentAlignment = HorizontalAlignment.Stretch,
        VerticalContentAlignment = VerticalAlignment.Stretch
    };
    private Grid sheets = new();
    private readonly StackPanel documentControls = new() { Spacing = 10 };
    private readonly StackPanel labelControls = new() { Spacing = 10 };
    private readonly StackPanel pagesControls = new() { Spacing = 10 };
    private readonly StackPanel bookletControls = new() { Spacing = 6 };
    private readonly ScrollViewer settingsScroll = new() { Padding = new(14, 12, 18, 14), HorizontalContentAlignment = HorizontalAlignment.Stretch };
    private readonly ListView sources = new() { MaxHeight = 202, SelectionMode = ListViewSelectionMode.Single,
        ItemContainerStyle = StyleFor("ResultItem"), Visibility = Visibility.Collapsed };
    private readonly TextBlock sourceCount = RustyUi.Cell("No files", numeric: true, muted: true);
    private readonly TextBox range = new() { Header = "Page selection", PlaceholderText = "All pages", MaxLength = 1024 };
    private readonly ComboBox paper = Choice("Paper", "A4", "US Letter");
    private readonly ComboBox nup = Choice("Pages per side", "1", "2", "4");
    private readonly ComboBox duplex = Choice("Sides", "One-sided", "Duplex · long edge", "Duplex · short edge");
    private readonly NumberBox margin = Number("Margin (mm)", 0, 35, 7);
    private readonly CheckBox binding = new() { Content = "Bind on the right" };
    private readonly CheckBox fold = new() { Content = "Print fold marks" };
    private readonly TextBox pdfName = new() { Header = "New PDF name", Text = "Print layout", MaxLength = 120 };
    private readonly TextBlock printerName = Note("Select a printer in Printers & queue to print directly.");
    private readonly TextBlock stockSummary = Note("");
    private readonly TextBlock legend = new() { TextWrapping = TextWrapping.Wrap };
    private readonly StackPanel sideFiles = new() { Spacing = 8 };
    private readonly Button breakdown = new() { Content = "Sources" };
    private readonly TextBlock hint = Note("");
    private readonly TextBlock step = RustyUi.Cell("", numeric: true, muted: true);
    private readonly TextBlock zoomValue = RustyUi.Cell("100%", numeric: true);
    private readonly TextBlock operation = Note("");
    private readonly TextBox jump = new() { Width = 54, MaxLength = 3, TextAlignment = TextAlignment.Center };
    private readonly Image proof = new() { Stretch = Stretch.Uniform };
    private readonly ScrollViewer viewport = new()
    {
        HorizontalScrollMode = ScrollMode.Enabled, HorizontalScrollBarVisibility = ScrollBarVisibility.Auto,
        HorizontalContentAlignment = HorizontalAlignment.Center, VerticalContentAlignment = VerticalAlignment.Center
    };
    private readonly ScrollViewer emptyProof = new()
    {
        HorizontalContentAlignment = HorizontalAlignment.Center, VerticalContentAlignment = VerticalAlignment.Center
    };
    private readonly StackPanel preparing = new() { Spacing = 10, MaxWidth = 360 };
    private readonly Grid proofControls = new() { RowSpacing = 8 };
    private readonly Grid activity = new() { ColumnSpacing = 12, Visibility = Visibility.Collapsed, Margin = new(0, 0, 0, 10) };
    private readonly Button backSide = IconButton("\uE76B", "Previous side");
    private readonly Button nextSide = IconButton("\uE76C", "Next side");
    private Button cancelOutput = new();
    private Grid? surface;
    private Desk desk, reviewedDesk;
    private long revision;
    private int side, sides;
    private double zoom = 1;
    private bool occupied, writing, importing, layoutChanged;
    private string? reviewedSettings;
    private readonly DispatcherTimer layoutClock = new() { Interval = TimeSpan.FromMilliseconds(320) };
    private int proofVersion;
    private bool rendering;

    private static TextBlock Note(string text)
    {
        var note = Caption(text);
        note.TextWrapping = TextWrapping.Wrap;
        note.TextTrimming = TextTrimming.None;
        return note;
    }

    private static StackPanel Column(params UIElement[] elements)
    {
        var box = new StackPanel { Spacing = 10 };
        foreach (var item in elements) box.Children.Add(item);
        return box;
    }

    private static StackPanel Strip(params UIElement[] elements)
    {
        var row = Column(elements);
        row.Orientation = Orientation.Horizontal;
        row.Spacing = 8;
        return row;
    }

    private static Grid FieldAction(FrameworkElement field, FrameworkElement action)
    {
        action.VerticalAlignment = VerticalAlignment.Bottom;
        var group = RustyUi.Cells((field, 1), (action, 1));
        group.ColumnDefinitions[1].Width = GridLength.Auto;
        return group;
    }

    private static Grid WorkArea(FrameworkElement rail, FrameworkElement work, double minRailWidth, double weight)
    {
        const double split = 704;
        var panes = RustyUi.Pair(rail, work, split, weight);
        panes.RowDefinitions[0].Height = new GridLength(.85, GridUnitType.Star);
        panes.RowDefinitions[1].Height = new GridLength(0);
        panes.SizeChanged += (_, args) =>
        {
            bool stacked = args.NewSize.Width < split;
            panes.ColumnDefinitions[0].MinWidth = stacked ? 0 : minRailWidth;
            panes.ColumnDefinitions[0].MaxWidth = stacked ? double.PositiveInfinity : 430;
            panes.RowDefinitions[1].Height = stacked ? new GridLength(1, GridUnitType.Star) : new GridLength(0);
        };
        return panes;
    }

    private static Grid ListHeader(Grid cells)
    {
        cells.Padding = new Thickness(12, 4, 14, 4);
        return cells;
    }

    private static ComboBox Choice(string title, params string[] items) => new()
    {
        Header = title, ItemsSource = items, SelectedIndex = 0, HorizontalAlignment = HorizontalAlignment.Stretch, MinWidth = 0
    };

    private static NumberBox Number(string title, double min, double max, double value) => new()
    {
        Header = title, Minimum = min, Maximum = max, Value = value, MinWidth = 0,
        SpinButtonPlacementMode = NumberBoxSpinButtonPlacementMode.Compact
    };

    private static double Amount(NumberBox box)
    {
        if (!double.IsFinite(box.Value)) throw new InvalidOperationException($"Enter a value for {box.Header}.");
        return box.Value;
    }

    private static int Whole(NumberBox box)
    {
        double number = Amount(box);
        if (number != Math.Round(number)) throw new InvalidOperationException($"Use a whole number for {box.Header}.");
        return (int)number;
    }

    private void Watch(params Control[] controls)
    {
        void Changed()
        {
            if (!occupied && desk is Desk.Pages or Desk.Booklet && sources.Items.Count > 0) layoutChanged = true;
            InvalidateProof();
        }
        foreach (var control in controls)
        {
            switch (control)
            {
                case ComboBox combo: combo.SelectionChanged += (_, _) => Changed(); break;
                case NumberBox number: number.ValueChanged += (_, _) => Changed(); break;
                case TextBox text: text.TextChanged += (_, _) => Changed(); break;
                case CheckBox check: check.Click += (_, _) => Changed(); break;
            }
        }
    }

    private void BuildPages()
    {
        ReceivePathsAsync = ImportPathsAsync;
        Root.AllowDrop = true;
        Root.DragOver += (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.AcceptedOperation = occupied ? DataPackageOperation.None : DataPackageOperation.Copy;
            args.Handled = true;
        };
        Root.Drop += async (_, args) =>
        {
            if (!args.DataView.Contains(StandardDataFormats.StorageItems)) return;
            args.Handled = true;
            var data = args.DataView;
            await GuardAsync(async () => await ImportPathsAsync((await data.GetStorageItemsAsync()).Select(p => p.Path).ToArray()));
        };
        layoutClock.Tick += async (_, _) => await UpdateLayoutProofAsync();
        CanClosePreviewAsync = async () =>
        {
            if (occupied)
            {
                Notify("Wait for the current operation to finish, or cancel it.");
                return false;
            }
            return !LabelsChanged && !layoutChanged || await ConfirmAsync("Discard layout edits?",
                "Unsaved page order, settings, label text and merge templates only live in this window. Sources and saved sheet presets will not change.", "Discard");
        };
        cancelOutput = ActionButton("Cancel output", async () =>
        {
            if (!writing && !importing) return;
            await CallAsync(new { op = "cancel" });
            operation.Text = importing ? "Stopping after the current document…" : "Stopping after the current side…";
        });
        activity.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        activity.ColumnDefinitions.Add(new());
        activity.ColumnDefinitions.Add(new() { Width = GridLength.Auto });
        Grid.SetColumn(operation, 1);
        Grid.SetColumn(cancelOutput, 2);
        activity.Children.Add(new ProgressBar { IsIndeterminate = true, Width = 88, VerticalAlignment = VerticalAlignment.Center });
        activity.Children.Add(operation);
        activity.Children.Add(cancelOutput);
        station.RowDefinitions.Add(new() { Height = GridLength.Auto });
        station.RowDefinitions.Add(new());
        Grid.SetRow(body, 1);
        station.Children.Add(activity);
        station.Children.Add(body);
        BuildDocumentControls();
        BuildLabelControls();
        BuildDeviceControls();
        BuildProof();
        void Register(Desk page, string title, string glyph)
        {
            var host = new Grid();
            var commands = page == Desk.Printers
                ? RustyUi.Toolbar(ActionButton("Refresh", RefreshDevicesAsync, true))
                : RustyUi.Toolbar(ActionButton("Preview", ReviewAsync, true), ActionButton("Export PDF…", ExportPdfAsync),
                    ActionButton("Print…", PrintAsync));
            AddPage(title, glyph, host, () => ShowDeskAsync(page, host), commands);
        }
        Register(Desk.Pages, "Pages", "\uE8A5");
        Register(Desk.Booklet, "Booklet", "\uE736");
        Register(Desk.Labels, "Labels", "\uE8EC");
        Register(Desk.Printers, "Printers & queue", "\uE749");
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control, async () =>
        {
            if (desk == Desk.Labels) await GuardAsync(OpenCsvAsync);
            else await GuardAsync(() => OpenDocumentsAsync(false));
        });
        AddAccelerator(VirtualKey.O, VirtualKeyModifiers.Control | VirtualKeyModifiers.Shift,
            async () => await GuardAsync(() => OpenDocumentsAsync(true)));
        AddAccelerator(VirtualKey.S, VirtualKeyModifiers.Control, async () =>
        {
            if (desk != Desk.Printers) await GuardAsync(ExportPdfAsync);
        });
        AddAccelerator(VirtualKey.P, VirtualKeyModifiers.Control, async () =>
        {
            if (desk != Desk.Printers) await GuardAsync(PrintAsync);
        });
        AddAccelerator(VirtualKey.F5, VirtualKeyModifiers.None, async () =>
            await GuardAsync(desk == Desk.Printers ? RefreshDevicesAsync : ReviewAsync));
    }

    private async Task ShowDeskAsync(Desk page, Grid host)
    {
        surface?.Children.Clear();
        surface = host;
        host.Children.Add(station);
        desk = page;
        body.Content = page == Desk.Printers ? devices : sheets;
        if (page == Desk.Printers)
        {
            layoutClock.Stop();
            return;
        }
        liveRefresh.IsOn = false;
        bool labels = page == Desk.Labels;
        documentControls.Visibility = ShowIf(!labels);
        pagesControls.Visibility = ShowIf(page == Desk.Pages);
        bookletControls.Visibility = ShowIf(page == Desk.Booklet);
        labelControls.Visibility = ShowIf(labels);
        settingsScroll.ChangeView(null, 0, null);
        if (reviewedDesk == page && reviewedSettings != null) return;
        InvalidateProof();
        if (occupied) return;
        if (labels && stocks.ValueKind == JsonValueKind.Undefined)
            await RunAsync("Loading label sheets…", LoadStocksAsync);
        else if (!labels && sources.Items.Count > 0) await ReviewAsync();
    }

    private async Task RunAsync(string message, Func<Task> work)
    {
        if (occupied) return;
        occupied = true;
        body.IsEnabled = false;
        activity.Visibility = Visibility.Visible;
        cancelOutput.Visibility = Visibility.Collapsed;
        operation.Text = message;
        try { await work(); }
        finally
        {
            writing = importing = false;
            activity.Visibility = Visibility.Collapsed;
            body.IsEnabled = true;
            occupied = false;
        }
    }

    private void BuildDocumentControls()
    {
        AutomationProperties.SetName(sources, "Source documents in print order");
        sources.Header = ListHeader(SourceRow("File", "Pages", true));
        var up = IconButton("\uE74A", "Move file earlier");
        var down = IconButton("\uE74B", "Move file later");
        var remove = IconButton("\uE74D", "Remove file from layout");
        up.Click += async (_, _) => await GuardAsync(() => ArrangeAsync(-1));
        down.Click += async (_, _) => await GuardAsync(() => ArrangeAsync(1));
        remove.Click += async (_, _) => await GuardAsync(() => ArrangeAsync(null));
        void UpdateSelection()
        {
            int index = sources.SelectedIndex;
            up.IsEnabled = index > 0;
            down.IsEnabled = index >= 0 && index + 1 < sources.Items.Count;
            remove.IsEnabled = index >= 0;
        }
        sources.SelectionChanged += (_, _) => UpdateSelection();
        UpdateSelection();
        var open = ActionButton("Open…", () => OpenDocumentsAsync(false));
        var append = ActionButton("Add…", () => OpenDocumentsAsync(true));
        ToolTipService.SetToolTip(open, "Replace the file list (Ctrl+O)");
        ToolTipService.SetToolTip(append, "Append files (Ctrl+Shift+O)");
        documentControls.Children.Add(Row(Heading("Documents"), new Grid(), sourceCount));
        documentControls.Children.Add(RustyUi.Toolbar(open, append, Strip(up, down, remove)));
        documentControls.Children.Add(sources);
        documentControls.Children.Add(Note("Drop PDFs or images to append. Up to 64 files, 128 MiB and 256 pages. Open a CSV separately for labels."));
        documentControls.Children.Add(range);
        documentControls.Children.Add(Note("Numbered across files. Use commas or ranges, e.g. 1,3-6,9,8-7."));
        documentControls.Children.Add(RustyUi.Cells((paper, 1), (margin, 1)));
        pagesControls.Children.Add(RustyUi.Cells((nup, 1), (duplex, 1.68)));
        pagesControls.Children.Add(Note("Two-up uses landscape. Pages fit inside each slot without cropping; the margin applies to every slot."));
        bookletControls.Children.Add(binding);
        bookletControls.Children.Add(fold);
        bookletControls.Children.Add(Note("Printed in landscape with short-edge duplex. Blank pages complete the folded stack. Nest with the first sheet outermost."));
        documentControls.Children.Add(pagesControls);
        documentControls.Children.Add(bookletControls);
        Watch(range, paper, margin, nup, duplex, binding, fold);
    }

    private static Grid SourceRow(string file, string pages, bool header = false) =>
        RustyUi.Cells((RustyUi.Cell(file, muted: header), 2.5), (RustyUi.Cell(pages, numeric: true, muted: header), 1));

    private Task OpenDocumentsAsync(bool append) => RunAsync("Opening documents…", async () =>
    {
        var picker = new FileOpenPicker();
        WinRT.Interop.InitializeWithWindow.Initialize(picker, Hwnd);
        foreach (var extension in new[] { ".pdf", ".png", ".jpg", ".jpeg", ".tif", ".tiff", ".bmp", ".webp" })
            picker.FileTypeFilter.Add(extension);
        var files = await picker.PickMultipleFilesAsync();
        if (files.Count == 0) return;
        await ImportAsync(files.Select(f => f.Path).ToArray(), append);
    });

    private Task ImportPathsAsync(string[] paths)
    {
        if (occupied) throw new InvalidOperationException("Finish the current operation before opening more files.");
        return RunAsync("Checking inputs…", () => ImportAsync(paths, true));
    }

    private async Task<bool> CanResetSelectionAsync(bool replace) =>
        string.IsNullOrWhiteSpace(range.Text) && (!replace || !layoutChanged) ||
        await ConfirmAsync("Reset page selection?", replace
            ? "Opening documents replaces the current file list and resets the selection to all pages."
            : "Changing the file list resets the current page selection to all pages.", "Continue");

    private async Task ImportAsync(string[] paths, bool append)
    {
        bool csv = paths.Length == 1 && string.Equals(Path.GetExtension(paths[0]), ".csv", StringComparison.OrdinalIgnoreCase);
        if (csv ? !await ReplaceTemplateAsync() : !await CanResetSelectionAsync(!append)) return;
        var target = desk == Desk.Booklet ? Desk.Booklet : Desk.Pages;
        int previous = append ? sources.Items.Count : 0;
        var result = await CallAsync(new { op = "import", paths, append });
        if (result.GetProperty("busy").GetBoolean())
        {
            importing = true;
            cancelOutput.Content = "Cancel import";
            cancelOutput.Visibility = Visibility.Visible;
            result = await AwaitTaskAsync(result);
            importing = false;
            cancelOutput.Visibility = Visibility.Collapsed;
        }
        if (result.GetProperty("kind").GetString() == "csv")
        {
            if (desk != Desk.Labels) GoTo((int)Desk.Labels);
            ApplyCsv(result);
            if (stocks.ValueKind == JsonValueKind.Undefined) await LoadStocksAsync();
            return;
        }
        if (desk != target) GoTo((int)target);
        layoutChanged = previous > 0 || result.GetProperty("files").GetArrayLength() > 1;
        await UpdateSourcesAsync(result, previous);
    }

    private Task ArrangeAsync(int? shift) => RunAsync("Updating layout…", async () =>
    {
        int index = sources.SelectedIndex;
        int? target = index + shift;
        if (!await CanResetSelectionAsync(false)) return;
        var result = await CallAsync(new { op = "arrange", index, target });
        layoutChanged = result.GetProperty("files").GetArrayLength() > 0;
        await UpdateSourcesAsync(result, target ?? index);
    });

    private async Task UpdateSourcesAsync(JsonElement updated, int selected)
    {
        range.Text = "";
        sources.Items.Clear();
        foreach (var file in updated.GetProperty("files").EnumerateArray())
        {
            int start = file.GetProperty("first").GetInt32(), end = file.GetProperty("last").GetInt32();
            string pages = start == end ? $"{start}" : $"{start}–{end}";
            string name = file.GetProperty("name").GetString() ?? "";
            var row = SourceRow(name, pages);
            AutomationProperties.SetName(row, $"{name}, pages {pages}");
            sources.Items.Add(row);
        }
        sources.Visibility = ShowIf(sources.Items.Count > 0);
        sources.SelectedIndex = Math.Min(selected, sources.Items.Count - 1);
        int count = updated.GetProperty("count").GetInt32();
        string files = sources.Items.Count == 1 ? "1 file" : $"{sources.Items.Count} files";
        sourceCount.Text = count == 0 ? "No files" : $"{files} · {(count == 1 ? "1 page" : $"{count} pages")}";
        if (sources.SelectedItem != null) sources.ScrollIntoView(sources.SelectedItem);
        InvalidateProof(false);
        if (sources.Items.Count > 0 && desk is Desk.Booklet or Desk.Pages) await RenderLayoutAsync();
    }

    private void BuildProof()
    {
        settingsScroll.Content = Column(documentControls, labelControls, Heading("Output"), pdfName,
            Note("Export creates a new 300 dpi PDF. Print at actual size, one PDF page per side. Text is not searchable."),
            BuildPrinterPicker());
        var settings = Card(settingsScroll);
        settings.Padding = new Thickness(0);
        var preview = new Grid();
        proofControls.RowDefinitions.Add(new() { Height = GridLength.Auto });
        proofControls.RowDefinitions.Add(new());
        proofControls.RowDefinitions.Add(new() { Height = GridLength.Auto });
        AutomationProperties.SetName(proof, "Preview of the selected physical side");
        AutomationProperties.SetName(jump, "Side number, press Enter to go");
        ToolTipService.SetToolTip(jump, "Enter a side number and press Enter");
        viewport.Content = proof;
        viewport.SizeChanged += (_, _) => SizeProof();
        backSide.Click += async (_, _) => await GuardAsync(() => SideAsync(side - 1));
        nextSide.Click += async (_, _) => await GuardAsync(() => SideAsync(side + 1));
        jump.KeyDown += async (_, e) =>
        {
            if (e.Key != VirtualKey.Enter) return;
            e.Handled = true;
            await GuardAsync(() => SideAsync(int.TryParse(jump.Text, out int value) ? value - 1 : -1));
        };
        var smaller = IconButton("\uE71F", "Zoom out");
        var larger = IconButton("\uE8A3", "Zoom in");
        var fit = IconButton("\uE9A6", "Fit sheet");
        smaller.Click += (_, _) => { zoom = Math.Max(1, zoom / 1.4); SizeProof(); };
        larger.Click += (_, _) => { zoom = Math.Min(5, zoom * 1.4); SizeProof(); };
        fit.Click += (_, _) => { zoom = 1; SizeProof(); };
        zoomValue.MinWidth = 48;
        ToolTipService.SetToolTip(zoomValue, "Zoom relative to fit sheet");
        var magnification = Strip(smaller, zoomValue, fit, larger);
        magnification.HorizontalAlignment = HorizontalAlignment.Right;
        var controls = RustyUi.Pair(Strip(backSide, jump, step, nextSide), magnification, 400, 1.1);
        var sheet = RustyUi.Inset(viewport);
        sheet.Padding = new Thickness(6);
        Grid.SetRow(sheet, 1);
        AutomationProperties.SetName(breakdown, "Source pages on this side");
        ToolTipService.SetToolTip(breakdown, "Source pages on this side");
        breakdown.Flyout = new Flyout
        {
            Content = new ScrollViewer
            {
                Width = 270, MaxHeight = 242,
                Content = Column(Heading("Source pages on this side"), sideFiles)
            }
        };
        var summary = Column(legend, stockSummary);
        summary.Spacing = 3;
        var stockDetails = FieldAction(new ScrollViewer { Content = summary, MaxHeight = 86 }, breakdown);
        breakdown.VerticalAlignment = VerticalAlignment.Center;
        Grid.SetRow(stockDetails, 2);
        proofControls.Children.Add(controls);
        proofControls.Children.Add(sheet);
        proofControls.Children.Add(stockDetails);
        hint.TextAlignment = TextAlignment.Center;
        var rebuild = ActionButton("Build preview", ReviewAsync);
        rebuild.HorizontalAlignment = HorizontalAlignment.Center;
        preparing.Children.Add(hint);
        preparing.Children.Add(rebuild);
        preview.Children.Add(emptyProof);
        preview.Children.Add(proofControls);
        sheets = WorkArea(settings, preview, 334, .60);
    }

    private void SizeProof()
    {
        zoomValue.Text = $"{zoom:P0}";
        if (proof.Source is not BitmapImage bitmap || bitmap.PixelWidth == 0 || bitmap.PixelHeight == 0) return;
        if (viewport.ActualWidth <= 0 || viewport.ActualHeight <= 0) return;
        double ratio = Math.Min(viewport.ActualWidth / bitmap.PixelWidth, viewport.ActualHeight / bitmap.PixelHeight);
        proof.Width = ratio * bitmap.PixelWidth * zoom;
        proof.Height = ratio * bitmap.PixelHeight * zoom;
    }

    private bool PreviewAvailable => desk switch
    {
        Desk.Labels => labelMode.SelectedIndex == 1 ? header.Items.Count > 0 && !string.IsNullOrWhiteSpace(template.Text) : !string.IsNullOrWhiteSpace(manual.Text),
        Desk.Pages or Desk.Booklet => sources.Items.Count > 0,
        _ => false
    };

    private StackPanel StartLayout()
    {
        Border message;
        Button action;
        if (desk != Desk.Labels)
        {
            message = RustyUi.Empty("\uE8A5", "Drop PDFs or images here", desk == Desk.Booklet
                ? "Preview the front and back of each folded sheet before printing."
                : "Arrange files and check each printed side. Source files are never changed.");
            action = ActionButton("Open files…", () => OpenDocumentsAsync(false), true);
        }
        else if (labelMode.SelectedIndex == 1 && header.Items.Count == 0)
        {
            message = RustyUi.Empty("\uE8EC", "Choose a CSV", "Use a UTF-8 file with unique column names to build the label template.");
            action = ActionButton("Open CSV…", OpenCsvAsync, true);
        }
        else
        {
            bool merge = labelMode.SelectedIndex == 1;
            message = RustyUi.Empty("\uE8EC", merge ? "Compose a template" : "Enter label text", merge
                ? "Insert fields from the CSV or type their names in braces."
                : "Separate labels with a blank line. The sheet preview updates as you type.");
            action = ActionButton(merge ? "Edit template" : "Write labels", () =>
            {
                (merge ? template : manual).Focus(FocusState.Keyboard);
                return Task.CompletedTask;
            }, true);
        }
        action.HorizontalAlignment = HorizontalAlignment.Center;
        var prompt = Column(message, action);
        prompt.MaxWidth = 390;
        return prompt;
    }

    private void InvalidateProof(bool schedule = true)
    {
        proofVersion++;
        layoutClock.Stop();
        reviewedSettings = null;
        proof.Source = null;
        proofControls.Visibility = Visibility.Collapsed;
        emptyProof.Visibility = Visibility.Visible;
        if (!PreviewAvailable)
        {
            emptyProof.Content = StartLayout();
            return;
        }
        hint.Text = "Preparing the new layout…";
        emptyProof.Content = preparing;
        if (schedule) layoutClock.Start();
    }

    private async Task UpdateLayoutProofAsync()
    {
        if (occupied || rendering) return;
        layoutClock.Stop();
        if (!PreviewAvailable || reviewedSettings != null) return;
        rendering = true;
        int version = proofVersion;
        try
        {
            await GuardAsync(async () =>
            {
                try { await RenderLayoutVersionAsync(version); }
                catch (Exception e) when (e is PreviewException or InvalidOperationException)
                {
                    if (version == proofVersion) hint.Text = e.Message;
                }
            });
        }
        finally { rendering = false; }
    }

    private object LayoutSettings() => desk == Desk.Labels ? LabelSettings() : new
    {
        kind = "documents", booklet = desk == Desk.Booklet, paper = paper.SelectedIndex == 0 ? "A4" : "Letter",
        range = range.Text, margin = Amount(margin), right = binding.IsChecked == true, fold = fold.IsChecked == true,
        nup = 1 << nup.SelectedIndex, duplex = duplex.SelectedIndex
    };

    private Task ReviewAsync() => RunAsync("Rendering the first side…", RenderLayoutAsync);

    private async Task RenderLayoutAsync()
    {
        InvalidateProof(false);
        int version = proofVersion;
        try { await RenderLayoutVersionAsync(version); }
        catch (Exception error) when (error is PreviewException or InvalidOperationException)
        {
            if (version == proofVersion) hint.Text = error.Message;
            throw;
        }
    }

    private async Task RenderLayoutVersionAsync(int version)
    {
        var page = desk;
        var settings = LayoutSettings();
        var result = await CallAsync(new { op = "preview", settings, guides = showGuides.IsChecked == true });
        if (version != proofVersion) return;
        zoom = 1;
        await DisplayProofAsync(result, page, JsonSerializer.Serialize(settings), version);
    }

    private void CheckProof()
    {
        if (reviewedDesk != desk || reviewedSettings == null || reviewedSettings != JsonSerializer.Serialize(LayoutSettings()))
            throw new InvalidOperationException("Preview the current settings before exporting or printing.");
    }

    private Task SideAsync(int index) => RunAsync("Rendering side…", async () =>
    {
        CheckProof();
        jump.Text = (side + 1).ToString();
        if (index < 0 || index >= sides) throw new InvalidOperationException($"Choose a side from 1 to {sides}.");
        var page = reviewedDesk;
        var settings = reviewedSettings;
        int version = proofVersion;
        var result = await CallAsync(new { op = "side", revision, index, guides = showGuides.IsChecked == true });
        await DisplayProofAsync(result, page, settings, version);
    });

    private async Task DisplayProofAsync(JsonElement result, Desk page, string? settings, int version)
    {
        using var stream = new InMemoryRandomAccessStream();
        using (var writer = new DataWriter(stream))
        {
            writer.WriteBytes(result.GetProperty("image").GetBytesFromBase64());
            await writer.StoreAsync();
            writer.DetachStream();
        }
        stream.Seek(0);
        var bitmap = new BitmapImage();
        await bitmap.SetSourceAsync(stream);
        if (version != proofVersion || desk != page && desk != Desk.Printers) return;
        var info = result.GetProperty("info");
        revision = info.GetProperty("revision").GetInt64();
        side = info.GetProperty("side").GetInt32();
        sides = info.GetProperty("sides").GetInt32();
        jump.Text = (side + 1).ToString();
        step.Text = $"/ {sides}";
        backSide.IsEnabled = side > 0;
        nextSide.IsEnabled = side + 1 < sides;
        legend.Text = info.GetProperty("legend").GetString() ?? "";
        int count = info.GetProperty("sheets").GetInt32();
        stockSummary.Text = $"{(count == 1 ? "1 sheet" : $"{count} sheets")} · {info.GetProperty("stock")}";
        var slots = info.GetProperty("slots");
        breakdown.Visibility = ShowIf(slots.GetArrayLength() > 0);
        sideFiles.Children.Clear();
        foreach (var slot in slots.EnumerateArray())
        {
            var source = new TextBlock { Text = slot.GetString() ?? "", TextWrapping = TextWrapping.Wrap, IsTextSelectionEnabled = true };
            var number = RustyUi.Cell($"{sideFiles.Children.Count + 1}", numeric: true, muted: true);
            sideFiles.Children.Add(RustyUi.Cells((number, 1), (source, 8)));
        }
        reviewedDesk = page;
        reviewedSettings = settings;
        emptyProof.Visibility = Visibility.Collapsed;
        proofControls.Visibility = Visibility.Visible;
        proof.Source = bitmap;
        SizeProof();
        viewport.ChangeView(0, 0, null);
    }

    private Task ExportPdfAsync() => RunAsync("Preparing PDF…", async () =>
    {
        CheckProof();
        string name = pdfName.Text.Trim();
        if (name.Length == 0 || name.EndsWith('.') || name.IndexOfAny(Path.GetInvalidFileNameChars()) >= 0)
            throw new InvalidOperationException("Enter a new PDF name without path separators or trailing periods.");
        if (!name.EndsWith(".pdf", StringComparison.OrdinalIgnoreCase)) name += ".pdf";
        if (await OpenFolderAsync() is not string folder) return;
        CheckProof();
        string path = Path.Combine(folder, name);
        var saved = desk;
        await AwaitOutputAsync(await CallAsync(new { op = "export", revision, path }));
        if (saved != Desk.Labels) layoutChanged = false;
    });

    private async Task AwaitOutputAsync(JsonElement result)
    {
        writing = true;
        cancelOutput.Content = "Cancel output";
        cancelOutput.Visibility = Visibility.Visible;
        result = await AwaitTaskAsync(result);
        writing = false;
        cancelOutput.Visibility = Visibility.Collapsed;
        Notify(result.GetProperty("message").GetString() ?? "Completed.", InfoBarSeverity.Success);
    }

    private async Task<JsonElement> AwaitTaskAsync(JsonElement result)
    {
        while (result.GetProperty("busy").GetBoolean())
        {
            await Task.Delay(200);
            result = await CallAsync(new { op = "progress" });
            if (result.TryGetProperty("message", out var value) && value.GetString() is { Length: > 0 } message)
                operation.Text = message;
        }
        return result;
    }
}
