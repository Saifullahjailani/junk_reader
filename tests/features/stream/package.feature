Feature: The package tells its version and documents every name it has

  Scenario: The version is the one installed
    Then junk_reader.__version__ is the version of the installed package

  Scenario: Every public name is in __all__, and each is documented
    Then every public name of junk_reader is in __all__, and __all__ has no other
    And every name in __all__ is told of in the package's docstring
    And every attribute of Stream has a docstring of its own
