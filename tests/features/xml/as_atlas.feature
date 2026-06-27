Feature: What lxml can't read back is lost, as ATLAS loses it
  These are kept as ATLAS reads them, so both give the same rows and issues. Each loss
  is noted as an issue, but the text lost is not in it.

  Scenario: What is after the root on its line is lost
    Given a file "a.xml" holding "<r><u>1</u><u>2</u></r><r><u>3</u></r>\n"
    When it is read
    Then the column "value" of "u" is ["1", "2"]
    And the issues of "u" are [[1, "broken", "read on: Extra content at the end of the document"]]

  Scenario: A quote that never closes ends what can be read
    Given a file "a.xml" holding "<r><u a=\"1>x</u><u>2</u></r>\n"
    When it is read
    Then the tables are ["a"]
    And "a" kept 0 rows
    And the issues of "a" are [[1, "broken", "the file ends too early"], [1, "blank", "dropped"]]

  Scenario: Lines that end in CR alone all are line 1
    Given a file "a.xml" holding "<r>\r<u>1</u>\r<u>2</u>\r</r>\r"
    When it is read
    Then the rows of "u" are [{"_line": 1, "value": "1"}, {"_line": 1, "value": "2"}]

  Scenario: Elements deeper than 2048 levels end what can be read
    Given a file "a.xml" with elements 2100 deep in a record
    When it is read with {"record_tag": "u"}
    Then the column "id" of "u" is ["1"]
    And the issues of "u" are [[1, "broken", "read on: Excessive depth in document: 2048, use XML_PARSE_HUGE option"], [1, "broken", "the file ends too early"]]

  Scenario: A file that says what an entity is may be only 256 levels deep
    Given a file "a.xml" with an entity, and elements 300 deep in a record
    When it is read with {"record_tag": "u"}
    Then the column "id" of "u" is ["1"]
    And the issues of "u" are [[2, "broken", "read on: Excessive depth in document: 256, use XML_PARSE_HUGE option"], [2, "broken", "the file ends too early"]]

  Scenario: A comment after the root is taken for the file ending too early
    Given a file "a.xml" holding "<r><u>1</u><u>2</u></r>\n<!-- c -->\n"
    When it is read
    Then the issues of "u" are [[2, "broken", "the file ends too early"]]

  Scenario: The attributes of a root that a preview cuts are lost, its singles kept
    Given a file "a.xml" holding "<r a=\"1\"><s>x</s><u>1</u><u>2</u><u>3</u></r>"
    When it is read with {"most_bytes": 40}
    Then the column "value" of "u" is ["1", "2"]
    And the rows of "a" are [{"_line": 1, "s": "x"}]
    And an issue of "u" is [1, "broken", "the file ends too early"]
