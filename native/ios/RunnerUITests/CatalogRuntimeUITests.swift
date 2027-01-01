import XCTest

// Disposable simulator, actual WebView controls and system confirmation dialogs.
// This tests a pinned public-domain catalog; a missing source is a test failure.
final class CatalogRuntimeUITests: XCTestCase {
  private let title = "克苏鲁的呼唤"
  private let source = "iOS CI public catalog"
  private let url = "https://raw.githubusercontent.com/Jangtsorngnan/openbook-public-library/e3a91571ed650db0f8e785836c8e8a24d3909f8a/catalog.json"

  private func element(_ root: XCUIElement, _ label: String, identifier: String = "") -> XCUIElement {
    root.descendants(matching: .any).matching(NSPredicate(format: "label == %@ OR identifier == %@ OR (%@ != '' AND identifier == %@)", label, label, identifier, identifier)).firstMatch
  }
  private func tap(_ root: XCUIElement, _ label: String, identifier: String = "", timeout: TimeInterval = 30) {
    let button = root.buttons.matching(NSPredicate(format:"label == %@",label)).firstMatch
    let item = button.exists ? button : element(root,label,identifier:identifier)
    XCTAssertTrue(item.waitForExistence(timeout: timeout), "Missing \(label)")
    if item.exists { item.tap() }
  }
  private func confirm(_ app: XCUIApplication) {
    let alert = app.alerts["确认书库操作"]
    XCTAssertTrue(alert.waitForExistence(timeout: 45))
    let next = alert.buttons["继续"]
    XCTAssertTrue(next.exists)
    if next.exists { next.tap() }
  }
  override func tearDownWithError() throws {
    if (testRun?.failureCount ?? 0) > 0 { print(XCUIApplication().debugDescription) }
  }
  func testPinnedPublicCatalogAcquisition() throws {
    continueAfterFailure = false
    let app = XCUIApplication()
    app.launch()
    let web = app.webViews.firstMatch
    XCTAssertTrue(web.waitForExistence(timeout: 45))
    tap(web,"私人")
    XCTAssertTrue(web.staticTexts.matching(NSPredicate(format:"label BEGINSWITH %@", "私人书架")).firstMatch.waitForExistence(timeout:20))
    tap(web,"更多",identifier:"advancedSearch")
    tap(web,"导入与订阅",identifier:"sourcesButton")
    tap(web,"管理来源",identifier:"sourceOptions")
    let name = web.textFields.matching(NSPredicate(format:"label == %@ OR identifier == %@", "名称", "name")).firstMatch
    XCTAssertTrue(name.waitForExistence(timeout: 15))
    name.tap(); name.typeText(source)
    let address = web.textFields.matching(NSPredicate(format:"label == %@ OR identifier == %@ OR placeholderValue == %@", "源地址", "url", "GitHub 仓库或 catalog.json")).firstMatch
    XCTAssertTrue(address.waitForExistence(timeout: 15))
    // The software keyboard and input accessory cover the lower field. Navigate
    // using the real WebKit keyboard accessory rather than tapping behind it.
    let nextField = app.toolbars.buttons.matching(NSPredicate(format:"label IN %@",["Next","下一项","下一个"])).firstMatch
    XCTAssertTrue(nextField.waitForExistence(timeout: 10) && nextField.isEnabled && nextField.isHittable)
    nextField.tap()
    address.typeText(url)
    let doneTyping = app.toolbars.buttons.matching(NSPredicate(format:"label IN %@",["Done","完成"])).firstMatch
    XCTAssertTrue(doneTyping.waitForExistence(timeout: 10) && doneTyping.isHittable)
    doneTyping.tap()
    let keyboardGone = XCTNSPredicateExpectation(predicate:NSPredicate(format:"exists == false"),object:app.keyboards.firstMatch)
    XCTAssertEqual(XCTWaiter.wait(for:[keyboardGone],timeout:10),.completed)
    tap(web,"订阅"); confirm(app); confirm(app)
    let selected = web.descendants(matching:.any).matching(NSPredicate(format:"label CONTAINS %@ OR value CONTAINS %@",source,source)).firstMatch
    XCTAssertTrue(selected.waitForExistence(timeout: 100),"New subscription not displayed")
    tap(web,"关闭",identifier:"closeSources")
    tap(web,"公共")
    tap(web,"来源",identifier:"sourcePicker")
    let option = app.descendants(matching:.any).matching(NSPredicate(format:"label == %@",source+"（非官方）")).firstMatch
    if option.waitForExistence(timeout: 10) { option.tap() }
    else {
      let wheel = app.pickerWheels.firstMatch
      XCTAssertTrue(wheel.waitForExistence(timeout: 10),"Source select inaccessible")
      wheel.adjust(toPickerWheelValue:source+"（非官方）")
      let done=app.buttons.matching(NSPredicate(format:"label IN %@",["完成","Done"])).firstMatch
      if done.exists { done.tap() }
    }
    tap(web,title+" · 获取",timeout:100); confirm(app)
    XCTAssertTrue(web.buttons.matching(NSPredicate(format:"label == %@",title+" · 阅读")).firstMatch.waitForExistence(timeout:320),"Public acquisition did not finish")
    // The hosted test independently checks the actual private copy and chapter.
  }
}
