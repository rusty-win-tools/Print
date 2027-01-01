using System.Text.Json;
using Microsoft.UI.Xaml;
using Microsoft.UI.Xaml.Automation;
using Microsoft.UI.Xaml.Controls;

namespace RustyPreview;

public sealed partial class MainWindow
{
    private readonly Grid devices = new();
    private Grid printerPanes = new();
    private readonly ScrollViewer noPrinters = new()
    {
        HorizontalContentAlignment = HorizontalAlignment.Center, VerticalContentAlignment = VerticalAlignment.Center
    };
    private readonly ListView printerList = new() { MaxHeight = 360, SelectionMode = ListViewSelectionMode.Single, ItemContainerStyle = StyleFor("ResultItem") };
    private readonly TextBox findPrinter = new() { Header = "Installed printers", PlaceholderText = "Search name, port or driver" };
    private readonly TextBlock listStatus = Note("No printers queried.");
    private readonly TextBlock selectedName = Heading("Choose a printer");
    private readonly StackPanel selectedInfo = new() { Spacing = 6 };
    private readonly TextBlock queueStatus = Note("");
    private readonly ListView jobs = new() { MaxHeight = 284, SelectionMode = ListViewSelectionMode.Single, ItemContainerStyle = StyleFor("ResultItem") };
    private readonly StackPanel jobInfo = new() { Spacing = 6 };
    private readonly Panel printerActions = RustyUi.Toolbar();
    private readonly Panel jobActions = RustyUi.Toolbar();
    private readonly ToggleSwitch liveRefresh = new()
    {
        Header = "Refresh every 10 seconds", IsEnabled = false, OnContent = "Live", OffContent = "Manual"
    };
    private readonly DispatcherTimer refreshClock = new() { Interval = TimeSpan.FromSeconds(10) };
    private readonly ComboBox outputDevice = new()
    {
        Header = "Output printer", PlaceholderText = "Refresh to choose a printer",
        IsEnabled = false, HorizontalAlignment = HorizontalAlignment.Stretch
    };
    private JsonElement snapshot;
    private string? selectedPrinter;

    private StackPanel BuildPrinterPicker()
    {
        outputDevice.SelectionChanged += async (_, _) =>
        {
            if (occupied || outputDevice.SelectedItem is not string name || name == selectedPrinter) return;
            await GuardAsync(() => RunAsync("Reading selected queue…", async () =>
            {
                try { await ReadPrintersAsync(name); }
                finally { outputDevice.SelectedItem = selectedPrinter; }
            }));
        };
        return Column(outputDevice, printerName,
            RustyUi.Toolbar(ActionButton("Refresh printers", RefreshDevicesAsync),
                ActionButton("View queue", () => { GoTo((int)Desk.Printers); return Task.CompletedTask; })),
            Note("Refreshing or selecting a printer reads its Windows queue and may contact spool servers. PDF export works offline."));
    }

    private static Grid PrinterRow(FrameworkElement name, string count, bool header = false) =>
        RustyUi.Cells((name, 3.9), (RustyUi.Cell(count, numeric: true, muted: header), 1));

    private static Grid JobRow(string id, FrameworkElement document, string status, string pages, bool header = false) =>
        RustyUi.Cells((RustyUi.Cell(id, numeric: true, muted: header), .7), (document, 2.55),
            (RustyUi.Cell(status, muted: header), 1.35), (RustyUi.Cell(pages, numeric: true, muted: header), 1.15));

    private static Grid PropertyRow(string name, string value, bool numeric = false)
    {
        var field = RustyUi.Cell(value, numeric);
        field.TextWrapping = TextWrapping.Wrap;
        field.TextTrimming = TextTrimming.None;
        field.IsTextSelectionEnabled = true;
        return RustyUi.Cells((RustyUi.Cell(name, muted: true), 1), (field, 3.4));
    }

    private void ShowPrinterPrompt(string title, string description)
    {
        printerPanes.Visibility = Visibility.Collapsed;
        var message = RustyUi.Empty("\uE749", title, description);
        message.MaxWidth = 456;
        noPrinters.Content = message;
        noPrinters.Visibility = Visibility.Visible;
    }

    private void BuildDeviceControls()
    {
        AutomationProperties.SetName(printerList, "Installed printers");
        AutomationProperties.SetName(jobs, "Print jobs for the active printer");
        printerList.Header = ListHeader(PrinterRow(RustyUi.Cell("Printer / status", muted: true), "Jobs", true));
        jobs.Header = ListHeader(JobRow("ID", RustyUi.Cell("Document / owner", muted: true), "Status", "Pages", true));
        var choose = ActionButton("Use selected printer", async () =>
        {
            if (printerList.SelectedItem is not FrameworkElement { Tag: string name })
                throw new InvalidOperationException("Refresh and select a printer first.");
            await RunAsync("Reading printer queue…", () => ReadPrintersAsync(name));
        }, true);
        choose.IsEnabled = false;
        printerList.SelectionChanged += (_, _) => choose.IsEnabled = printerList.SelectedIndex >= 0;
        var catalog = new ScrollViewer
        {
            HorizontalContentAlignment = HorizontalAlignment.Stretch, Padding = new(14, 12, 18, 14),
            Content = Column(findPrinter, printerList, listStatus, choose)
        };
        catalog.SizeChanged += (_, args) => printerList.MaxHeight = Math.Max(148, args.NewSize.Height - 164);
        findPrinter.TextChanged += (_, _) => FilterPrinters();
        selectedName.TextWrapping = TextWrapping.Wrap;
        selectedName.TextTrimming = TextTrimming.None;
        jobs.SelectionChanged += (_, _) => SelectJob();
        liveRefresh.Toggled += (_, _) =>
        {
            if (liveRefresh.IsOn) refreshClock.Start();
            else refreshClock.Stop();
        };
        refreshClock.Tick += async (_, _) =>
        {
            if (desk != Desk.Printers || !liveRefresh.IsOn || occupied || !AppWindow.IsVisible) return;
            await GuardAsync(RefreshDevicesAsync);
        };
        var queue = Card(Column(Row(Heading("Queue"), new Grid(), liveRefresh), queueStatus, jobs, jobInfo, jobActions,
            Note("Only manage authorized jobs. Queue commands can affect other users. A dash means Windows has no page count.")));
        var detail = Column(Card(Column(selectedName, selectedInfo, printerActions)), queue);
        var scroll = new ScrollViewer { Padding = new(0, 0, 10, 6), Content = detail, HorizontalContentAlignment = HorizontalAlignment.Stretch };
        scroll.SizeChanged += (_, args) => jobs.MaxHeight = Math.Clamp(args.NewSize.Height - 360, 184, 430);
        var rail = Card(catalog);
        rail.Padding = new Thickness(0);
        printerPanes = WorkArea(rail, scroll, 282, .52);
        devices.Children.Add(printerPanes);
        devices.Children.Add(noPrinters);
        ShowPrinterPrompt("Refresh to load printers",
            "Windows may contact network printers and spool servers when reading a queue. You can export PDFs without a printer.");
    }

    private void FilterPrinters()
    {
        if (snapshot.ValueKind != JsonValueKind.Object) return;
        printerList.Items.Clear();
        string query = findPrinter.Text.Trim();
        var all = snapshot.GetProperty("devices");
        foreach (var device in all.EnumerateArray())
        {
            string name = device.GetProperty("name").GetString() ?? "";
            string search = $"{name}\n{device.GetProperty("driver")}\n{device.GetProperty("port")}";
            if (!search.Contains(query, StringComparison.OrdinalIgnoreCase)) continue;
            string badge = device.GetProperty("default").GetBoolean() ? "Default · " : "";
            string status = $"{badge}{device.GetProperty("status")}";
            var label = Column(RustyUi.Cell(name), RustyUi.Cell(status, muted: true));
            label.Spacing = 3;
            var entry = PrinterRow(label, device.GetProperty("jobs").ToString());
            entry.Tag = name;
            AutomationProperties.SetName(entry, $"{name}, {status}, {device.GetProperty("jobs")} jobs");
            printerList.Items.Add(entry);
            if (name == selectedPrinter) printerList.SelectedItem = entry;
        }
        printerList.Visibility = ShowIf(printerList.Items.Count > 0);
        listStatus.Text = printerList.Items.Count == 0 ? "No matches. Try another name, port or driver."
            : $"{printerList.Items.Count} of {all.GetArrayLength()} printers";
    }

    private Task RefreshDevicesAsync() => RunAsync("Reading installed printers and queue…", () => ReadPrintersAsync(selectedPrinter));

    private async Task ReadPrintersAsync(string? name)
    {
        JsonElement? selectedJob = jobs.SelectedIndex >= 0 && name == selectedPrinter
            ? snapshot.GetProperty("jobs")[jobs.SelectedIndex] : null;
        try { snapshot = await CallAsync(new { op = "devices", name }); }
        catch
        {
            liveRefresh.IsOn = false;
            listStatus.Text = "Couldn’t refresh. Previously displayed information may be outdated.";
            throw;
        }
        selectedPrinter = snapshot.GetProperty("selected").GetString();
        outputDevice.ItemsSource = snapshot.GetProperty("devices").EnumerateArray().Select(d => d.GetProperty("name").GetString()).ToArray();
        outputDevice.SelectedItem = selectedPrinter;
        outputDevice.IsEnabled = outputDevice.Items.Count > 0;
        FilterPrinters();
        if (outputDevice.Items.Count == 0)
            ShowPrinterPrompt("No installed printers", "Add a printer in Windows, then select Refresh. PDF export is still available.");
        else
        {
            noPrinters.Visibility = Visibility.Collapsed;
            printerPanes.Visibility = Visibility.Visible;
        }
        liveRefresh.IsEnabled = selectedPrinter != null;
        if (!liveRefresh.IsEnabled) liveRefresh.IsOn = false;
        printerActions.Children.Clear();
        jobs.Items.Clear();
        jobs.Visibility = Visibility.Collapsed;
        SelectJob();
        selectedName.Text = selectedPrinter ?? "No active printer";
        selectedInfo.Children.Clear();
        queueStatus.Text = "No active queue.";
        printerName.Text = "Select a printer in Printers & queue to print directly.";
        if (snapshot.GetProperty("warning").GetString() is string warning) Notify(warning, InfoBarSeverity.Warning);
        if (selectedPrinter == null)
        {
            selectedInfo.Children.Add(Note("Choose a printer and select Use selected printer."));
            return;
        }
        var device = snapshot.GetProperty("devices").EnumerateArray().First(d => d.GetProperty("name").GetString() == selectedPrinter);
        bool paused = device.GetProperty("paused").GetBoolean();
        bool isDefault = device.GetProperty("default").GetBoolean();
        string location = device.GetProperty("location").GetString() ?? "";
        selectedInfo.Children.Add(PropertyRow("Status", $"{(isDefault ? "Windows default · " : "")}{device.GetProperty("status")}"));
        selectedInfo.Children.Add(PropertyRow("Driver", device.GetProperty("driver").ToString()));
        selectedInfo.Children.Add(PropertyRow("Port", device.GetProperty("port").ToString()));
        if (location.Length > 0) selectedInfo.Children.Add(PropertyRow("Location", location));
        printerName.Text = $"Printer: {selectedPrinter}  ·  {device.GetProperty("status")}";
        if (!isDefault) printerActions.Children.Add(ActionButton("Set as default…", () => DeviceActionAsync("default")));
        printerActions.Children.Add(ActionButton(paused ? "Resume queue…" : "Pause queue…",
            () => DeviceActionAsync(paused ? "resume_queue" : "pause_queue")));
        foreach (var job in snapshot.GetProperty("jobs").EnumerateArray())
        {
            int pages = job.GetProperty("pages").GetInt32();
            string total = pages == 0 ? "—" : pages.ToString();
            var document = job.GetProperty("document").ToString();
            var owner = job.GetProperty("owner").ToString();
            var title = Column(RustyUi.Cell(document), RustyUi.Cell(owner, muted: true));
            title.Spacing = 3;
            var printed = $"{job.GetProperty("printed")} / {total}";
            var item = JobRow(job.GetProperty("id").ToString(), title, job.GetProperty("status").ToString(), printed);
            AutomationProperties.SetName(item, $"Job {job.GetProperty("id")}, {document}, {owner}, {job.GetProperty("status")}, {printed} pages");
            jobs.Items.Add(item);
            if (selectedJob is JsonElement previous && selectedPrinter == name &&
                previous.GetProperty("id").GetUInt32() == job.GetProperty("id").GetUInt32() &&
                previous.GetProperty("submitted").GetString() == job.GetProperty("submitted").GetString() &&
                previous.GetProperty("document").GetString() == job.GetProperty("document").GetString() &&
                previous.GetProperty("owner").GetString() == job.GetProperty("owner").GetString())
                jobs.SelectedIndex = jobs.Items.Count - 1;
        }
        jobs.Visibility = ShowIf(jobs.Items.Count > 0);
        queueStatus.Text = snapshot.GetProperty("queueError").GetString() ?? jobs.Items.Count switch
        {
            0 => "Queue is empty.",
            1 => "1 job. Select it for details.",
            _ => $"{jobs.Items.Count} jobs. Select an entry for details."
        };
    }

    private void SelectJob()
    {
        jobActions.Children.Clear();
        jobInfo.Children.Clear();
        int index = jobs.SelectedIndex;
        jobInfo.Visibility = jobActions.Visibility = ShowIf(index >= 0);
        if (index < 0 || snapshot.ValueKind != JsonValueKind.Object) return;
        var job = snapshot.GetProperty("jobs")[index];
        bool paused = job.GetProperty("paused").GetBoolean();
        jobInfo.Children.Add(PropertyRow("Document", job.GetProperty("document").ToString()));
        jobInfo.Children.Add(PropertyRow("Owner", job.GetProperty("owner").ToString()));
        jobInfo.Children.Add(PropertyRow("Status", job.GetProperty("status").ToString()));
        jobInfo.Children.Add(PropertyRow("Submitted", job.GetProperty("submitted").ToString()));
        jobInfo.Children.Add(PropertyRow("Position", job.GetProperty("position").ToString(), true));
        jobInfo.Children.Add(PropertyRow("Bytes", $"{job.GetProperty("bytes").GetUInt32():N0}", true));
        jobActions.Children.Add(ActionButton(paused ? "Resume…" : "Pause…",
            () => DeviceActionAsync(paused ? "resume_job" : "pause_job", index)));
        jobActions.Children.Add(ActionButton("Restart…", () => DeviceActionAsync("restart_job", index)));
        jobActions.Children.Add(ActionButton("Cancel job…", () => DeviceActionAsync("cancel_job", index)));
    }

    private Task PrintAsync()
    {
        if (occupied) return Task.CompletedTask;
        CheckProof();
        if (selectedPrinter != null) return DeviceActionAsync("print");
        GoTo((int)Desk.Printers);
        Notify("Refresh, choose a printer, then return to the layout and select Print.");
        return Task.CompletedTask;
    }

    private Task DeviceActionAsync(string command, int? job = null) => RunAsync("Checking request…", async () =>
    {
        if (selectedPrinter == null) throw new InvalidOperationException("Choose a printer first.");
        bool sending = command == "print";
        if (sending) CheckProof();
        var request = await CallAsync(new { op = "prepare", name = selectedPrinter, command, job, revision });
        bool approved = await ConfirmAsync(request.GetProperty("title").GetString() ?? "Confirm",
            request.GetProperty("detail").GetString() ?? "", request.GetProperty("accept").GetString() ?? "Continue");
        if (!approved)
        {
            await CallAsync(new { op = "decline" });
            return;
        }
        if (sending) CheckProof();
        operation.Text = sending ? "Preparing to print…" : "Sending request to Windows…";
        var result = await CallAsync(new { op = "confirm", prompt = request.GetProperty("prompt").GetUInt64() });
        if (sending)
        {
            bool document = desk != Desk.Labels;
            await AwaitOutputAsync(result);
            if (document) layoutChanged = false;
        }
        else
        {
            Notify(result.GetProperty("message").GetString() ?? "Request sent.", InfoBarSeverity.Success);
            await ReadPrintersAsync(selectedPrinter);
        }
    });

    partial void OnPreviewClosed()
    {
        refreshClock.Stop();
        layoutClock.Stop();
        proofVersion++;
    }
}
