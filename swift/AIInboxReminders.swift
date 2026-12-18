import EventKit
import Foundation

struct ReminderSpec: Codable {
    let name: String
    let body: String
    let due_date: String?
    let url: String?
}

struct ReminderOut: Codable {
    let id: String
    let name: String
    let body: String?
    let due_date: String?
    let url: String?
    let completed: Bool
    let created_at: Double?
}

struct HelperOutput: Codable {
    let ok: Bool
    let reminders: [ReminderOut]?
    let id: String?
    let code: String?
    let error: String?
}

func writeJSON(_ value: HelperOutput, to handle: FileHandle) {
    let encoder = JSONEncoder()
    if let data = try? encoder.encode(value) {
        handle.write(data)
        handle.write(Data([0x0a]))
    }
}

func succeed(_ value: HelperOutput) -> Never {
    writeJSON(value, to: FileHandle.standardOutput)
    exit(0)
}

func fail(_ code: String, _ message: String) -> Never {
    writeJSON(
        HelperOutput(ok: false, reminders: nil, id: nil, code: code, error: message),
        to: FileHandle.standardError
    )
    exit(1)
}

func readStdinData() -> Data {
    let data = FileHandle.standardInput.readDataToEndOfFile()
    if data.isEmpty {
        fail("input", "expected JSON reminder spec on stdin")
    }
    return data
}

func decodeSpec() -> ReminderSpec {
    let data = readStdinData()
    do {
        return try JSONDecoder().decode(ReminderSpec.self, from: data)
    } catch {
        fail("input", "cannot decode reminder spec: \(error.localizedDescription)")
    }
}

func ensureAccess(store: EKEventStore) {
    let status = EKEventStore.authorizationStatus(for: .reminder)
    if #available(macOS 14.0, *) {
        if status == .fullAccess {
            return
        }
        if status == .denied || status == .restricted || status == .writeOnly {
            fail(
                "permission_denied",
                "Full Reminders access is not granted; allow the sync point in System Settings > Privacy & Security > Reminders"
            )
        }
        var granted = false
        var requestError: Error?
        let semaphore = DispatchSemaphore(value: 0)
        store.requestFullAccessToReminders { ok, error in
            granted = ok
            requestError = error
            semaphore.signal()
        }
        semaphore.wait()
        if !granted {
            let detail = requestError?.localizedDescription ?? "access denied"
            fail("permission_denied", "Reminders access was not granted: \(detail)")
        }
    } else {
        if status == .authorized {
            return
        }
        if status == .denied || status == .restricted {
            fail(
                "permission_denied",
                "Reminders access is not granted; allow the sync point in System Settings > Privacy & Security > Reminders"
            )
        }
        var granted = false
        let semaphore = DispatchSemaphore(value: 0)
        store.requestAccess(to: .reminder) { ok, _ in
            granted = ok
            semaphore.signal()
        }
        semaphore.wait()
        if !granted {
            fail("permission_denied", "Reminders access was not granted")
        }
    }
}

func findList(_ store: EKEventStore, _ name: String) -> EKCalendar {
    let calendars = store.calendars(for: .reminder)
    if let exact = calendars.first(where: { $0.title == name }) {
        return exact
    }
    if let folded = calendars.first(where: { $0.title.caseInsensitiveCompare(name) == .orderedSame }) {
        return folded
    }
    fail("list_not_found", "Reminders list \"\(name)\" not found")
}

func fetchAll(_ store: EKEventStore, _ calendar: EKCalendar) -> [EKReminder] {
    let predicate = store.predicateForReminders(in: [calendar])
    var result: [EKReminder] = []
    let semaphore = DispatchSemaphore(value: 0)
    store.fetchReminders(matching: predicate) { reminders in
        result = reminders ?? []
        semaphore.signal()
    }
    semaphore.wait()
    return result
}

func parseDueDate(_ value: String?) -> DateComponents? {
    guard let value = value, !value.isEmpty else {
        return nil
    }
    let parts = value.split(separator: "-")
    guard parts.count == 3,
          let year = Int(parts[0]),
          let month = Int(parts[1]),
          let day = Int(parts[2])
    else {
        fail("invalid_due_date", "due_date must be YYYY-MM-DD: \(value)")
    }
    return DateComponents(year: year, month: month, day: day)
}

func dueDateString(_ components: DateComponents?) -> String? {
    guard let components = components,
          let year = components.year,
          let month = components.month,
          let day = components.day
    else {
        return nil
    }
    return String(format: "%04d-%02d-%02d", year, month, day)
}

func parseURL(_ value: String?) -> URL? {
    guard let value = value, !value.isEmpty else {
        return nil
    }
    guard let url = URL(string: value), let scheme = url.scheme, !scheme.isEmpty else {
        fail("invalid_url", "url is not valid: \(value)")
    }
    return url
}

func apply(_ spec: ReminderSpec, to reminder: EKReminder) {
    reminder.title = spec.name
    reminder.notes = spec.body
    reminder.dueDateComponents = parseDueDate(spec.due_date)
    reminder.url = parseURL(spec.url)
}

func output(_ reminder: EKReminder) -> ReminderOut {
    ReminderOut(
        id: reminder.calendarItemIdentifier,
        name: reminder.title ?? "",
        body: reminder.notes,
        due_date: dueDateString(reminder.dueDateComponents),
        url: reminder.url?.absoluteString,
        completed: reminder.isCompleted,
        created_at: reminder.creationDate?.timeIntervalSince1970
    )
}

func reminderById(
    _ store: EKEventStore,
    _ id: String,
    in calendar: EKCalendar
) -> EKReminder? {
    guard let item = store.calendarItem(withIdentifier: id) else {
        return nil
    }
    guard let reminder = item as? EKReminder else {
        fail("wrong_type", "item \(id) is not a reminder")
    }
    if reminder.calendar?.calendarIdentifier != calendar.calendarIdentifier {
        fail("wrong_list", "reminder \(id) is not in list \"\(calendar.title)\"")
    }
    return reminder
}

let arguments = CommandLine.arguments
guard arguments.count >= 3 else {
    fail("usage", "usage: ai-inbox-reminders <list|create|update|delete> <list-name> [id]")
}
let action = arguments[1]
let listName = arguments[2]

let store = EKEventStore()
ensureAccess(store: store)
let calendar = findList(store, listName)

switch action {
case "list":
    let reminders = fetchAll(store, calendar).map(output).sorted { lhs, rhs in
        let left = lhs.created_at ?? 0
        let right = rhs.created_at ?? 0
        if left != right {
            return left < right
        }
        return lhs.id < rhs.id
    }
    succeed(HelperOutput(ok: true, reminders: reminders, id: nil, code: nil, error: nil))

case "create":
    let spec = decodeSpec()
    let reminder = EKReminder(eventStore: store)
    reminder.calendar = calendar
    apply(spec, to: reminder)
    do {
        try store.save(reminder, commit: true)
    } catch {
        fail("save_failed", "cannot create reminder: \(error.localizedDescription)")
    }
    succeed(
        HelperOutput(
            ok: true,
            reminders: nil,
            id: reminder.calendarItemIdentifier,
            code: nil,
            error: nil
        )
    )

case "update":
    guard arguments.count >= 4 else {
        fail("usage", "update requires a reminder id")
    }
    let id = arguments[3]
    let spec = decodeSpec()
    guard let reminder = reminderById(store, id, in: calendar) else {
        fail("not_found", "reminder \(id) not found")
    }
    apply(spec, to: reminder)
    do {
        try store.save(reminder, commit: true)
    } catch {
        fail("save_failed", "cannot update reminder: \(error.localizedDescription)")
    }
    succeed(HelperOutput(ok: true, reminders: nil, id: id, code: nil, error: nil))

case "delete":
    guard arguments.count >= 4 else {
        fail("usage", "delete requires a reminder id")
    }
    let id = arguments[3]
    if let reminder = reminderById(store, id, in: calendar) {
        do {
            try store.remove(reminder, commit: true)
        } catch {
            fail("delete_failed", "cannot delete reminder: \(error.localizedDescription)")
        }
    }
    succeed(HelperOutput(ok: true, reminders: nil, id: id, code: nil, error: nil))

default:
    fail("usage", "unknown action \(action)")
}
