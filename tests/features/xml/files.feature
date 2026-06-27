Feature: XML files, packed or not, their start, and reading on from a place

  Scenario Outline: An XML file packed as <name> is read
    Given the users packed as "<name>"
    When it is read
    Then the column "name" of "user" is ["alice", "bob"]

    Examples:
      | name          |
      | users.xml.bz2 |
      | a.zip         |
      | a.tar.xz      |
      | a.7z          |
      | a.cpio        |

  Scenario: A preview shows the records
    Given a file "a.xml" holding "<r><u><n>1</n></u><u><n>2</n></u></r>"
    When it is read with {"most_bytes": 1000}
    Then the tables are ["u"]
    And the rows of "u" are [{"_line": 1, "n": "1"}, {"_line": 1, "n": "2"}]
    And there are no issues

  Scenario: A record that a preview cuts is left out
    Given a file "a.xml" of 9 records
    Then every preview of it from half its size shows whole records, of columns ["id", "n"]

  Scenario: The reader is found by the file's name or its first bytes
    Then there is a reader "xml" of ".xml" files
    And the reader of "leak" that begins with "<?xml" is "xml"
    And the reader of "users.xml.gz" that begins with "{" is "xml"

  Scenario: Read in parts, stopped and begun again from its place, it is read as at once
    Given a file "people.xml" of 4000 people
    When it is read 1500 rows at a time, going on from its place
    Then the rows, tables and issues are those read at once
    And "person" kept 4000 rows
