/**
 * @file model.cpp
 * @brief Basic classes to describe a MIP model
 *
 * @author Domenico Salvagnin
 */

#include "model.h"
#include "string.h"
#include <assert.h>
#include <stdio.h>
#include <iostream>
#include <iomanip>
#include <cmath>

#include <algorithm>
#include <fstream>
#include <numeric>
#include <sstream>
#include <stdexcept>

Var::Var(const char* _name, VarType _type, const Rational& _lb, const Rational& _ub, const Rational& _obj)
   : name(_name), type(_type), lb(_lb), ub(_ub), objCoef(_obj) {}

bool Var::checkBounds(const Rational& boundTolerance) const
{
   // compute lb tolerance
   Rational absx(value);
   absx.abs();
   Rational abslb(lb);
   abslb.abs();
   Rational lbtol(1);
   max(lbtol, lbtol, abslb);
   max(lbtol, lbtol, absx);
   lbtol *= boundTolerance;
   // compute ub tolerance
   Rational absub(ub);
   absub.abs();
   Rational ubtol(1);
   max(ubtol, ubtol, absub);
   max(ubtol, ubtol, absx);
   ubtol *= boundTolerance;
   // compute relaxed bounds
   Rational relaxedLb(lb);
   relaxedLb -= lbtol;
   Rational relaxedUb(ub);
   relaxedUb += ubtol;
   if( (hasLower && value < relaxedLb) || (hasUpper && value > relaxedUb) )
   {
      std::cerr << "Failed bound check: ";
      print(std::cerr);
      std::cerr << std::endl;
      return false;
   }
   return true;
}

bool Var::checkIntegrality(const Rational& intTolerance) const
{
   if( (type != CONTINUOUS) && !value.isInteger(intTolerance) )
   {
      std::cerr << "Failed integrality check: ";
      print(std::cerr);
      std::cerr << std::endl;
      return false;
   }
   return true;
}

void Var::boundsViolation(Rational& boundViol) const
{
   Rational lbViol;
   Rational ubViol;
   if (hasLower) sub(lbViol, lb, value);
   if( lbViol.isNegative() ) lbViol.toZero();
   if (hasUpper) sub(ubViol, value, ub);
   if( ubViol.isNegative() ) ubViol.toZero();
   max(boundViol, lbViol, ubViol);
}

void Var::integralityViolation(Rational& intViol) const
{
   intViol.toZero();
   if( type == CONTINUOUS ) return;
   value.integralityViolation(intViol);
}

void Var::print(std::ostream& out) const
{
   out << name << " [" << lb.toString() << "," << ub.toString() << "] ";
   switch(type)
   {
      case BINARY:
         out << "binary";
         break;
      case INTEGER:
         out << "integer";
         break;
      case CONTINUOUS:
         out << "continuous";
         break;
      default:
         out << "(unknown)";
   }
   out << ". Value: " << value.toString();
}

Constraint::Constraint(const char* _name, bool _redundant)
   : name(_name), type("<unknown>"), redundant(_redundant) {}

LinearConstraint::LinearConstraint(const char* _name, LinearType _lintype, const Rational& _lhs, const Rational& _rhs, bool _redundant)
   : Constraint(_name, _redundant), lintype(_lintype), lhs(_lhs), rhs(_rhs)
{
   type = "<linear>";
}

void LinearConstraint::push(Var* v, const Rational& c)
{
   if (!vars.empty() && vars.back() == v)
      coefs.back() += c;
   else if (!c.isZero())
   {
      vars.push_back(v);
      coefs.push_back(c);
   }
}

void LinearConstraint::combineCoefficients()
{
   const auto byIndex = [](const Var* a, const Var* b) { return a->index < b->index; };
   if (std::is_sorted(vars.begin(), vars.end(), byIndex))
      return;
   // COLUMNS cards for the same variable need not be contiguous.
   std::vector<size_t> order(vars.size());
   std::iota(order.begin(), order.end(), 0);
   std::sort(order.begin(), order.end(), [&](size_t a, size_t b) { return byIndex(vars[a], vars[b]); });
   auto oldVars = std::move(vars);
   auto oldCoefs = std::move(coefs);
   vars.clear();
   coefs.clear();
   for (size_t i : order)
      push(oldVars[i], oldCoefs[i]);
}

bool LinearConstraint::check(const Rational& tolerance) const
{
   // compute row activity (with its positive and negative parts)
   Rational posact;
   Rational negact;
   for( unsigned int i = 0; i < vars.size(); ++i )
   {
      Rational prod;
      mult(prod, coefs[i], vars[i]->value);
      if (prod.isPositive()) posact += prod;
      else                   negact += prod;
   }
   Rational activity;
   activity += posact;
   activity += negact;
   // check lhs
   // tolerance is: tolerance * max {pospart, negpart, |lhs|, 1}
   Rational abslhs(lhs);
   abslhs.abs();
   Rational lhstol(1);
   max(lhstol, lhstol, posact);
   max(lhstol, lhstol, negact);
   max(lhstol, lhstol, abslhs);
   lhstol *= tolerance;
   Rational relaxedLhs(lhs);
   relaxedLhs -= lhstol;
   // check rhs
   // tolerance is: tolerance * max {pospart, negpart, |rhs|, 1}
   Rational absrhs(rhs);
   absrhs.abs();
   Rational rhstol(1);
   max(rhstol, rhstol, posact);
   max(rhstol, rhstol, negact);
   max(rhstol, rhstol, absrhs);
   rhstol *= tolerance;
   Rational relaxedRhs(rhs);
   relaxedRhs += rhstol;
   // check lhs and rhs
   if ((hasLower() && activity < relaxedLhs) || (hasUpper() && activity > relaxedRhs))
   {
      std::cerr << std::setprecision(16) << "Failed check for cons " << name << ": "
                << activity.toDouble() << " not in [" << relaxedLhs.toDouble() << "," << relaxedRhs.toDouble() << "] -- Exact wrt linear tol: "
                << activity.toString() << " not in [" << relaxedLhs.toString() << "," << relaxedRhs.toString() << "]"
                << std::endl;
      return false;
   }
   return true;
}

void LinearConstraint::violation(Rational& viol) const
{
   // compute row activity
   Rational activity;
   for( unsigned int i = 0; i < vars.size(); ++i )
      activity.addProduct(coefs[i], vars[i]->value);
   // check lhs and rhs
   Rational lhsViol;
   Rational rhsViol;
   if (hasLower()) sub(lhsViol, lhs, activity);
   if( lhsViol.isNegative() ) lhsViol.toZero();
   if (hasUpper()) sub(rhsViol, activity, rhs);
   if( rhsViol.isNegative() ) rhsViol.toZero();
   max(viol, lhsViol, rhsViol);
}

void LinearConstraint::print(std::ostream& out) const
{
   out << name << " " << type << ": " << lhs.toString() << " <= ";
   for( unsigned int i = 0; i < vars.size(); ++i )
   {
      out << coefs[i].toString() << " " << vars[i]->name << " ";
   }
   out << "<= " << rhs.toString();
}

SOSConstraint::SOSConstraint(const char* _name, SOSType _sostype, bool _redundant)
   : Constraint(_name, _redundant), sostype(_sostype)
{
   type = "<SOS>";
}

void SOSConstraint::push(Var* v)
{
   vars.push_back(v);
}

bool SOSConstraint::check(const Rational& tolerance) const
{
   switch(sostype)
   {
   case TYPE_1:
      return checkType1(tolerance);
   case TYPE_2:
      return checkType2(tolerance);
   default :
      return false;
   }
   return false;
}

void SOSConstraint::violation(Rational& viol) const
{
   viol.toZero();
}

void SOSConstraint::print(std::ostream& out) const
{
   out << name << " " << type;
   if( sostype == TYPE_1 ) out << " 1: ";
   else if( sostype == TYPE_2 ) out << " 2: ";
   for( unsigned int i = 0; i < vars.size(); ++i )
   {
      out << vars[i]->name << " ";
   }
}

bool SOSConstraint::checkType1(const Rational& tolerance) const
{
   int cnt = 0;
   Rational lb;
   Rational ub;
   lb -= tolerance;
   ub += tolerance;
   // count number of non-zero variables
   for( unsigned int i = 0; i < vars.size(); ++i )
   {
      if((vars[i]->value < lb) || (vars[i]->value > ub))
         cnt++;
   }
   return (cnt <= 1);
}

bool SOSConstraint::checkType2(const Rational& tolerance) const
{
   int cnt = 0;
   Rational lb;
   Rational ub;
   lb -= tolerance;
   ub += tolerance;
   const unsigned int noIndex = -1;
   unsigned int firstIndex = noIndex;
   // count number of non-zero variables
   for( unsigned int i = 0; i < vars.size(); ++i )
   {
      if((vars[i]->value < lb) || (vars[i]->value > ub))
      {
         cnt++;
         if( firstIndex == noIndex)
            firstIndex = i;
      }
   }
   if( cnt > 2 )
      return false;
   if( cnt < 2 )
      return true;
   // check if var in position (firstIndex + 1) is non-zero
   if((vars[firstIndex + 1]->value < lb) || (vars[firstIndex + 1]->value > ub))
      return true;
   return false;
}

IndicatorConstraint::IndicatorConstraint(const char* _name, Var* _ifvar, bool _ifvalue, Constraint* _thencons, bool _redundant)
   : Constraint(_name, _redundant), ifvar(_ifvar), ifvalue(_ifvalue), thencons(_thencons)
{
   type = "<IND>";
}

IndicatorConstraint::~IndicatorConstraint()
{
   // an indicator constraint owns thencons
   delete thencons;
}

bool IndicatorConstraint::check(const Rational& tolerance) const
{
   Rational half(1,2);
   if (ifvar->value > half && !ifvalue) return true;
   if (ifvar->value < half && ifvalue) return true;
   // thencons must be satisifed
   return thencons->check(tolerance);
}

void IndicatorConstraint::violation(Rational& viol) const
{
   viol.toZero();
   Rational half(1,2);
   if (ifvar->value > half && !ifvalue) return;
   if (ifvar->value < half && ifvalue) return;
   // return violation of thencons
   thencons->violation(viol);
}

void IndicatorConstraint::print(std::ostream& out) const
{
   out << name << " " << type << ifvar->name << " == " << ifvalue << " -> ";
   thencons->print(out);
}

Model::Model() : objSense(MINIMIZE), hasObjectiveValue(false) {}

Model::~Model()
{
   // delete constraints
   std::map<std::string, Constraint*>::iterator citr = conss.begin();
   std::map<std::string, Constraint*>::iterator cend = conss.end();
   while( citr != cend )
   {
      delete citr->second;
      ++citr;
   }
   conss.clear();

   // delete vars
   std::map<std::string, Var*>::iterator vitr = vars.begin();
   std::map<std::string, Var*>::iterator vend = vars.end();
   while( vitr != vend )
   {
      delete vitr->second;
      ++vitr;
   }
   vars.clear();
}

Var* Model::getVar(const char* name) const
{
   std::map<std::string, Var*>::const_iterator itr = vars.find(name);
   if( itr != vars.end() ) return itr->second;
   return NULL;
}

Constraint* Model::getCons(const char* name) const
{
   std::map<std::string, Constraint*>::const_iterator itr = conss.find(name);
   if( itr != conss.end() ) return itr->second;
   return NULL;
}

void Model::pushVar(Var* var)
{
   std::string token = solutionName(var->name);
   if (token == "=obj=" || token == "=infeas=" || vars.count(token) || solAliases.count(token))
   {
      delete var;
      throw std::invalid_argument("ambiguous SOL variable name: " + token);
   }
   var->index = orderedVars.size();
   orderedVars.push_back(var);
   vars.emplace(var->name, var);
   if (token != var->name)
      solAliases.emplace(token, var);
}

void Model::pushCons(Constraint* cons)
{
   if (!conss.emplace(cons->name, cons).second)
   {
      std::string name = originalName(cons->name);
      delete cons;
      throw std::invalid_argument("duplicate row: " + name);
   }
   orderedConss.push_back(cons);
}

void Model::removeCons(const char* name)
{
   orderedConss.erase(std::remove(orderedConss.begin(), orderedConss.end(), getCons(name)), orderedConss.end());
   conss.erase(name);
}

unsigned int Model::numVars() const
{
   return vars.size();
}

unsigned int Model::numConss() const
{
   return conss.size();
}

std::string Model::originalName(const std::string& name) const
{
   std::string result = name;
   std::replace(result.begin(), result.end(), '\x1f', ' ');
   return result;
}

std::string Model::solutionName(const std::string& name) const
{
   std::string result = name;
   std::replace(result.begin(), result.end(), '\x1f', '_');
   return result;
}

bool Model::readSol(const char* filename)
{
   std::ifstream input(filename);
   if (!input)
      throw std::invalid_argument(std::string("cannot open SOL file: ") + filename);
   std::vector<bool> assigned(orderedVars.size());
   std::string line;
   size_t lineNumber = 0;
   while (std::getline(input, line))
   {
      ++lineNumber;
      std::istringstream fields(line);
      std::string name, text, extra;
      if (!(fields >> name))
         continue;
      try
      {
         if (!(fields >> text) || fields >> extra || line.find('\0') != std::string::npos
             || name.find('\x1f') != std::string::npos || text.size() > 4096)
            throw std::invalid_argument("expected a name and a numeric value");
         if (!hasObjectiveValue)
         {
            if (name != "=obj=")
               throw std::invalid_argument("expected an =obj= header");
            objectiveValue.fromString(text.c_str());
            hasObjectiveValue = true;
            continue;
         }
         Var* var = getVar(name.c_str());
         if (var == NULL)
         {
            auto alias = solAliases.find(name);
            if (alias != solAliases.end())
               var = alias->second;
         }
         if (var == NULL)
            throw std::invalid_argument("unexpected variable: " + name);
         if (assigned[var->index])
            throw std::invalid_argument("duplicate assignment: " + name);
         assigned[var->index] = true;
         var->value.fromString(text.c_str());
      }
      catch (const std::invalid_argument& error)
      {
         std::cerr << "SOL line " << lineNumber << ": " << error.what() << '\n';
         return false;
      }
   }
   if (!hasObjectiveValue || input.bad())
   {
      std::cerr << "Could not read an =obj= header and assignments from the SOL file\n";
      return false;
   }
   return true;
}

void Model::check(
   const Rational& intTolerance,
   const Rational& linearTolerance,
   bool& intFeasible,
   bool& linearFeasible,
   bool& correctObj,
   Rational& computedObjective) const
{
   // check vars first
   intFeasible = true;
   linearFeasible = true;
   std::map<std::string, Var*>::const_iterator vitr = vars.begin();
   std::map<std::string, Var*>::const_iterator vend = vars.end();
   while( vitr != vend && intFeasible && linearFeasible )
   {
      linearFeasible &= vitr->second->checkBounds(linearTolerance);
      intFeasible &= vitr->second->checkIntegrality(intTolerance);
      ++vitr;
   }

   // then check constraints
   std::map<std::string, Constraint*>::const_iterator citr = conss.begin();
   std::map<std::string, Constraint*>::const_iterator cend = conss.end();
   while( citr != cend && linearFeasible )
   {
      linearFeasible &= citr->second->check(linearTolerance);
      ++citr;
   }

   correctObj = true;
   // then check objective function
   if( hasObjectiveValue )
   {
      Rational objValPlus;
      Rational objvalMinus;

      vitr = vars.begin();
      while( vitr != vend )
      {
         Rational prod;

         mult(prod, vitr->second->objCoef, vitr->second->value);
         if (prod.isPositive()) objValPlus += prod;
         else                   objvalMinus += prod;

         ++vitr;
      }

      computedObjective = objOffset;
      computedObjective += objValPlus;
      computedObjective += objvalMinus;


      Rational absobj(objectiveValue);
      absobj.abs();
      Rational objtol(1);
      max(objtol, objtol, objValPlus);
      max(objtol, objtol, objvalMinus);
      max(objtol, objtol, absobj);
      objtol *= linearTolerance;

      Rational diff;
      sub(diff, computedObjective, objectiveValue);
      diff.abs();
      if (diff > objtol)
      {
         correctObj = false;
         std::cerr << std::setprecision(16) << "Failed objective value check: "
                   << objectiveValue.toDouble() << " != " << computedObjective.toDouble() << " -- Exact absolute diff: "
                   << diff.toString() << " > " << objtol.toString()
                   << std::endl;
      }
   }
   else
   {
      std::cerr << "Failed objective value check: No objective value given"
                << std::endl;
      correctObj = false;
   }
}

void Model::maxViolations(
   Rational& intViol,
   Rational& boundViol,
   Rational& rowViol) const
{
   // check vars first
   intViol.toZero();
   boundViol.toZero();
   rowViol.toZero();
   std::map<std::string, Var*>::const_iterator vitr = vars.begin();
   std::map<std::string, Var*>::const_iterator vend = vars.end();
   while( vitr != vend )
   {
      Rational viol;
      vitr->second->boundsViolation(viol);
      max(boundViol, viol, boundViol);
      vitr->second->integralityViolation(viol);
      max(intViol, viol, intViol);
      ++vitr;
   }
   // then check constraints
   std::map<std::string, Constraint*>::const_iterator citr = conss.begin();
   std::map<std::string, Constraint*>::const_iterator cend = conss.end();
   while( citr != cend )
   {
      Rational viol;
      citr->second->violation(viol);
      max(rowViol, viol, rowViol);
      ++citr;
   }
}

void Model::checkWrtExact(
   const std::string& solverStatus,
   const std::string& exactStatus,
   const Rational& exactObjVal,
   const Rational& linearTolerance,
   bool& feasibility,
   bool& objective) const
{
   feasibility = true;
   objective = true;
   if( solverStatus == "unknown" ) return;
   if( solverStatus == "stopped" )
   {
      if( exactStatus == "infeasible" ) std::cerr << "Warning: exactStatus says infeasible but we have a solution" << std::endl;
      return;
   }
   // we are in the case solverStatus == "solved"
   if( exactStatus == "infeasible" ) feasibility = false;
   // now we can check the objective value
   if( hasObjectiveValue )
   {
      Rational objVal;
      bool isMIP = false;

      std::map<std::string, Var*>::const_iterator vitr = vars.begin();
      std::map<std::string, Var*>::const_iterator vend = vars.end();
      while( vitr != vend )
      {
         if( vitr->second->type == Var::CONTINUOUS ) isMIP = true;
         ++vitr;
      }
      Rational diff;
      sub(diff, exactObjVal, objectiveValue);
      diff.abs();
      if( diff > linearTolerance )
      {
         std::cerr << "Failed absolute objective value check: if this is a MIP we will try something weaker"
                   << std::endl;
         // if error is greater than 0.1 fail in any case
         Rational maxAbsDiff(1, 10);
         if( diff > maxAbsDiff ) objective = false;
         else
         {
            // try a relative error of 10^-7 (but only if this is not a pure integer problem!)
            Rational one(1, 1);
            Rational relErr(1, 10000000);
            Rational magnitude(exactObjVal);
            magnitude.abs();
            max(magnitude, one, magnitude);
            mult(relErr, magnitude, relErr);
            if( isMIP && (diff < magnitude) ) objective = true;
            else objective = false;
         }
      }
      if( !objective )
      {
         std::cerr << std::setprecision(16) << "Failed objective value check: "
                   << objectiveValue.toDouble() << " != " << exactObjVal.toDouble() << " -- Exact absolute diff: "
                   << diff.toString() << " > " << linearTolerance.toString()
                   << std::endl;
      }
   }
   else
   {
      std::cerr << "Failed objective value check: No objective value given"
                << std::endl;
      objective = false;
   }
}

void Model::print(std::ostream& out) const
{
   out << "Model: " << modelName << std::endl;
   if( objSense == MINIMIZE )
      out << "Minimize ";
   else if( objSense == MAXIMIZE )
      out << "Maximize ";

   out << objName << ": ";
   std::map<std::string, Var*>::const_iterator vitr = vars.begin();
   std::map<std::string, Var*>::const_iterator vend = vars.end();
   while( vitr != vend )
   {
      out << vitr->second->objCoef.toString() << " " << vitr->second->name << " ";
      ++vitr;
   }
   out << std::endl;

   out << "s.t." << std::endl;
   std::map<std::string, Constraint*>::const_iterator citr = conss.begin();
   std::map<std::string, Constraint*>::const_iterator cend = conss.end();
   while( citr != cend )
   {
      citr->second->print(out);
      out << std::endl;
      ++citr;
   }

   out << "Vars:" << std::endl;
   vitr = vars.begin();
   vend = vars.end();
   while( vitr != vend )
   {
      vitr->second->print(out);
      out << std::endl;
      ++vitr;
   }
}

void Model::printSol(std::ostream& out) const
{
   out << "Solution: " << std::endl;
   std::map<std::string, Var*>::const_iterator vitr = vars.begin();
   std::map<std::string, Var*>::const_iterator vend = vars.end();
   while( vitr != vend )
   {
      out << vitr->second->name << " = " << vitr->second->value.toString() << std::endl;
      ++vitr;
   }
}

void Model::printBounds(std::ostream& out) const
{
   std::map<std::string, Var*>::const_iterator vitr = vars.begin();
   std::map<std::string, Var*>::const_iterator vend = vars.end();

   vitr = vars.begin();
   vend = vars.end();
   while( vitr != vend )
   {
      if ( vitr->second->type == Var::CONTINUOUS )
      {
         out << " LO bla       " << vitr->second->name << "                " << vitr->second->lb.toDouble() << std::endl;
         out << " UP bla       " << vitr->second->name << "                " << vitr->second->ub.toDouble() << std::endl;
      }
      else
      {
         //out << " LO bla       " << vitr->second->name << "                " << (int)(round(vitr->second->value.toDouble())) << std::endl;
         out << " FX bla       " << vitr->second->name << "                " << (int)(round(vitr->second->value.toDouble())) << std::endl;
      }
      ++vitr;
   }
}
