// Drives the counter on a simulator the way a user does: real taps through the system, the
// element tree read back through the accessibility elements EffectRuneView exposes.

import XCTest

@MainActor
final class CounterUITests: XCTestCase {
  override func setUp() async throws {
    continueAfterFailure = false
  }

  func testTappingIncrementUpdatesTheCount() throws {
    let app = XCUIApplication()
    app.launch()

    let count = app.descendants(matching: .any)["count"]
    XCTAssertTrue(count.waitForExistence(timeout: 20), app.debugDescription)
    XCTAssertEqual(count.value as? String, "0")
    attach(app, "before tap")

    let increment = app.descendants(matching: .any)["increment"]
    XCTAssertTrue(increment.exists, app.debugDescription)
    increment.tap()
    expect(count, equals: "1")
    increment.tap()
    expect(count, equals: "2")
    attach(app, "after two taps")

    app.descendants(matching: .any)["reset"].tap()
    expect(count, equals: "0")
  }

  private func expect(_ element: XCUIElement, equals value: String) {
    let predicate = NSPredicate(format: "value == %@", value)
    let found = expectation(for: predicate, evaluatedWith: element)
    wait(for: [found], timeout: 5)
  }

  private func attach(_ app: XCUIApplication, _ name: String) {
    let shot = XCTAttachment(screenshot: app.screenshot())
    shot.name = name
    shot.lifetime = .keepAlways
    add(shot)
  }
}
