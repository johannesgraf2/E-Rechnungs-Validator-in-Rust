<?xml version="1.0" encoding="UTF-8"?>
<!-- Kleine Regeldatei im Aufbau von SchXslt, so wie die KoSIT sie veröffentlicht. -->
<xsl:transform xmlns:xsl="http://www.w3.org/1999/XSL/Transform" xmlns:xs="http://www.w3.org/2001/XMLSchema"
               xmlns:schxslt="https://doi.org/10.5281/zenodo.1495494" xmlns:svrl="http://purl.oclc.org/dsdl/svrl"
               xmlns:r="urn:beispiel:rechnung" xmlns:k="urn:beispiel:kern" xmlns:u="urn:beispiel:hilfe" version="2.0">
  <xsl:output indent="yes"/>
  <xsl:function name="u:summe" as="xs:decimal">
    <xsl:param name="werte" as="element()*"/>
    <xsl:sequence select="if (empty($werte)) then 0 else xs:decimal($werte[1]) + u:summe($werte[position() &gt; 1])"/>
  </xsl:function>
  <xsl:param name="schxslt.validate.initial-document-uri" as="xs:string?"/>
  <xsl:param name="summe" select="/r:rechnung/r:summe"/>
  <xsl:variable name="nummern" select="'^[A-Z]-\d+$'"/>
  <xsl:template name="schxslt.validate">
    <xsl:apply-templates select="document($schxslt.validate.initial-document-uri)"/>
  </xsl:template>
  <xsl:template match="root()">
    <xsl:variable name="report" as="element(schxslt:report)">
      <schxslt:report><xsl:call-template name="d1e1"/></schxslt:report>
    </xsl:variable>
    <svrl:schematron-output title="Beispiel">
      <xsl:for-each select="$report/schxslt:document/schxslt:pattern">
        <xsl:sequence select="node()"/>
        <xsl:sequence select="../schxslt:rule[@pattern = current()/@id]/node()"/>
      </xsl:for-each>
    </svrl:schematron-output>
  </xsl:template>
  <xsl:template match="text() | @*" mode="#all" priority="-10"/>
  <xsl:template match="/" mode="#all" priority="-10">
    <xsl:apply-templates mode="#current" select="node()"/>
  </xsl:template>
  <xsl:template match="*" mode="#all" priority="-10">
    <xsl:apply-templates mode="#current" select="@*"/>
    <xsl:apply-templates mode="#current" select="node()"/>
  </xsl:template>
  <xsl:template name="d1e1">
    <schxslt:document>
      <schxslt:pattern id="d1e1"/>
      <schxslt:pattern id="d1e2"/>
      <xsl:apply-templates mode="d1e1" select="root()"/>
    </schxslt:document>
  </xsl:template>
  <xsl:template match="r:rechnung" priority="4" mode="d1e1">
    <xsl:param name="schxslt:patterns-matched" as="xs:string*"/>
    <xsl:variable name="zeilen" select="r:zeile"/>
    <xsl:choose>
      <xsl:when test="$schxslt:patterns-matched[. = 'd1e2']">
        <schxslt:rule pattern="d1e2"/>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="$schxslt:patterns-matched"/></xsl:next-match>
      </xsl:when>
      <xsl:otherwise>
        <schxslt:rule pattern="d1e2">
          <svrl:fired-rule><xsl:attribute name="context">r:rechnung</xsl:attribute></svrl:fired-rule>
          <xsl:if test="not(u:summe($zeilen/k:betrag) = $summe)">
            <svrl:failed-assert location="{schxslt:location(.)}" flag="fatal" id="S-1">
              <xsl:attribute name="test">u:summe($zeilen/k:betrag) = $summe</xsl:attribute>
              <svrl:text>[S-1] Summe <xsl:value-of select="$summe"/> statt <xsl:value-of select="u:summe($zeilen/k:betrag)"/></svrl:text>
            </svrl:failed-assert>
          </xsl:if>
          <xsl:if test="count($zeilen) &gt; 2">
            <svrl:successful-report location="{schxslt:location(.)}" role="information" id="S-2">
              <xsl:attribute name="test">count($zeilen) &gt; 2</xsl:attribute>
              <svrl:text>[S-2] viele Zeilen</svrl:text>
            </svrl:successful-report>
          </xsl:if>
        </schxslt:rule>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="($schxslt:patterns-matched, 'd1e2')"/></xsl:next-match>
      </xsl:otherwise>
    </xsl:choose>
  </xsl:template>
  <xsl:template match="k:nummer" priority="3" mode="d1e1">
    <xsl:param name="schxslt:patterns-matched" as="xs:string*"/>
    <xsl:choose>
      <xsl:when test="$schxslt:patterns-matched[. = 'd1e1']">
        <schxslt:rule pattern="d1e1"/>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="$schxslt:patterns-matched"/></xsl:next-match>
      </xsl:when>
      <xsl:otherwise>
        <schxslt:rule pattern="d1e1">
          <svrl:fired-rule><xsl:attribute name="context">k:nummer</xsl:attribute></svrl:fired-rule>
          <xsl:if test="not(matches(., $nummern))">
            <svrl:failed-assert location="{schxslt:location(.)}" flag="warning" id="N-1">
              <xsl:attribute name="test">matches(., $nummern)</xsl:attribute>
              <svrl:text>[N-1] ungültige Nummer</svrl:text>
            </svrl:failed-assert>
          </xsl:if>
        </schxslt:rule>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="($schxslt:patterns-matched, 'd1e1')"/></xsl:next-match>
      </xsl:otherwise>
    </xsl:choose>
  </xsl:template>
  <!-- Trifft auf k:nummer nicht mehr zu, weil die Regel davor im selben Muster schon gilt. -->
  <xsl:template match="k:*" priority="2" mode="d1e1">
    <xsl:param name="schxslt:patterns-matched" as="xs:string*"/>
    <xsl:choose>
      <xsl:when test="$schxslt:patterns-matched[. = 'd1e1']">
        <schxslt:rule pattern="d1e1"/>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="$schxslt:patterns-matched"/></xsl:next-match>
      </xsl:when>
      <xsl:otherwise>
        <schxslt:rule pattern="d1e1">
          <svrl:fired-rule><xsl:attribute name="context">k:*</xsl:attribute></svrl:fired-rule>
          <xsl:if test="not(string-length(.) = 2)">
            <svrl:failed-assert location="{schxslt:location(.)}" id="N-2">
              <xsl:attribute name="test">string-length(.) = 2</xsl:attribute>
              <svrl:text>[N-2] nicht zwei Zeichen</svrl:text>
            </svrl:failed-assert>
          </xsl:if>
        </schxslt:rule>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="($schxslt:patterns-matched, 'd1e1')"/></xsl:next-match>
      </xsl:otherwise>
    </xsl:choose>
  </xsl:template>
  <xsl:template match="@einheit | comment()" priority="1" mode="d1e1">
    <xsl:param name="schxslt:patterns-matched" as="xs:string*"/>
    <xsl:choose>
      <xsl:when test="$schxslt:patterns-matched[. = 'd1e2']">
        <schxslt:rule pattern="d1e2"/>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="$schxslt:patterns-matched"/></xsl:next-match>
      </xsl:when>
      <xsl:otherwise>
        <schxslt:rule pattern="d1e2">
          <svrl:fired-rule><xsl:attribute name="context">@einheit | comment()</xsl:attribute></svrl:fired-rule>
          <xsl:if test="not(. = 'C62')">
            <svrl:failed-assert location="{schxslt:location(.)}" flag="fatal" id="E-1">
              <xsl:attribute name="test">. = 'C62'</xsl:attribute>
              <svrl:text>[E-1] nur Stück</svrl:text>
            </svrl:failed-assert>
          </xsl:if>
        </schxslt:rule>
        <xsl:next-match><xsl:with-param name="schxslt:patterns-matched" as="xs:string*" select="($schxslt:patterns-matched, 'd1e2')"/></xsl:next-match>
      </xsl:otherwise>
    </xsl:choose>
  </xsl:template>
  <xsl:function name="schxslt:location" as="xs:string">
    <xsl:param name="node" as="node()"/>
    <xsl:variable name="segments" as="xs:string*">
      <xsl:for-each select="($node/ancestor-or-self::node())">
        <xsl:variable name="position"><xsl:number level="single"/></xsl:variable>
        <xsl:choose>
          <xsl:when test=". instance of element()">
            <xsl:value-of select="concat('Q{', namespace-uri(.), '}', local-name(.), '[', $position, ']')"/>
          </xsl:when>
          <xsl:when test=". instance of attribute()">
            <xsl:value-of select="concat('@Q{', namespace-uri(.), '}', local-name(.))"/>
          </xsl:when>
          <xsl:when test=". instance of processing-instruction()">
            <xsl:value-of select="concat('processing-instruction(&quot;', name(.), '&quot;)[', $position, ']')"/>
          </xsl:when>
          <xsl:when test=". instance of comment()">
            <xsl:value-of select="concat('comment()[', $position, ']')"/>
          </xsl:when>
          <xsl:when test=". instance of text()">
            <xsl:value-of select="concat('text()[', $position, ']')"/>
          </xsl:when>
          <xsl:otherwise/>
        </xsl:choose>
      </xsl:for-each>
    </xsl:variable>
    <xsl:value-of select="concat('/', string-join($segments, '/'))"/>
  </xsl:function>
</xsl:transform>
