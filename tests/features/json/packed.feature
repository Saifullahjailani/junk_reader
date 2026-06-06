Feature: Packed JSON files are read as they are unpacked

  Scenario Outline: Users of an NDJSON file packed as <packing>
    Given the users of an NDJSON file packed as "<packing>"
    When it is read
    Then the column "name" of "users" is ["alice", "bob"]

    Examples:
      | packing     |
      | bz2         |
      | zip of gzip |
      | tar.xz      |
      | 7z          |
      | cpio        |

  Scenario: JSON in a broken gzip is no JSON that ends early
    Given a file "users.json.gz" of 60000 records, stored and broken
    When it is read with {"reader": "json"}
    Then reading is refused with "the gzip file can't be read: CRC check failed"
